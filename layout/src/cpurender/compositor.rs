use std::collections::HashMap;

use agg_rust::{blur::stack_blur_rgba32, rendering_buffer::RowAccessor, trans_affine::TransAffine};
use azul_core::{
    geom::{LogicalPosition, LogicalRect, LogicalSize},
    resources::RendererResources,
};
use azul_css::props::{
    basic::{pixel::DEFAULT_FONT_SIZE, ColorU, FontRef},
    style::filter::StyleFilter,
};

#[allow(clippy::wildcard_imports)]
// widget/render module pulls in the css property/value types it builds with
use super::*;
use crate::{glyph_cache::GlyphCache, settings::render::PaintSwitches};

/// A row-major 3x3 matrix over column vectors `[x; y; 1]`:
/// `x' = (m0 x + m1 y + m2) / w`, `y' = (m3 x + m4 y + m5) / w`,
/// `w = m6 x + m7 y + m8`. The compositor's per-layer mapping, so a
/// perspective (`w` depending on x / y) composes through the layer tree like
/// any translation does.
pub type Mat3 = [f64; 9];

/// The identity mapping.
pub const MAT3_IDENTITY: Mat3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// `a * b` (apply `b` first, then `a`).
#[must_use]
pub fn mat3_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut out = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            out[r * 3 + c] = a[r * 3] * b[c] + a[r * 3 + 1] * b[3 + c] + a[r * 3 + 2] * b[6 + c];
        }
    }
    out
}

/// A pure translation.
#[must_use]
pub const fn mat3_translation(tx: f64, ty: f64) -> Mat3 {
    [1.0, 0.0, tx, 0.0, 1.0, ty, 0.0, 0.0, 1.0]
}

/// Is the third row the trivial `[0 0 1]` (no perspective)?
#[must_use]
pub const fn mat3_is_affine(m: &Mat3) -> bool {
    m[6] > -1e-12
        && m[6] < 1e-12
        && m[7] > -1e-12
        && m[7] < 1e-12
        && m[8] > 1.0 - 1e-9
        && m[8] < 1.0 + 1e-9
}

/// The affine part as agg's `TransAffine` (exact when [`mat3_is_affine`]).
#[must_use]
pub fn mat3_affine_part(m: &Mat3) -> TransAffine {
    // agg: x' = x*sx + y*shx + tx; y' = x*shy + y*sy + ty
    TransAffine::new_custom(m[0], m[3], m[1], m[4], m[2], m[5])
}
use crate::{
    solver3::display_list::{
        reference_frame_extent, BorderRadius, DisplayList, DisplayListItem, LocalScrollId,
    },
    text3::cache::FontManager,
};

const IDENTITY_EPSILON: f32 = 0.0001;

/// Does a reference frame's matrix leave its content where it is (the 2-D
/// part the compositor applies is the identity)? The one test the layer
/// builder promotes by, the animation culler maps by and the flat raster
/// paints a reference frame in place by.
#[must_use]
pub fn is_identity_2d(m: &[[f32; 4]; 4]) -> bool {
    (m[0][0] - 1.0).abs() < IDENTITY_EPSILON
        && m[0][1].abs() < IDENTITY_EPSILON
        && m[1][0].abs() < IDENTITY_EPSILON
        && (m[1][1] - 1.0).abs() < IDENTITY_EPSILON
        && m[3][0].abs() < IDENTITY_EPSILON
        && m[3][1].abs() < IDENTITY_EPSILON
        && has_no_perspective(m)
}

/// Is `w` of `m` over its z = 0 plane 1 everywhere (no perspective)? EXACTLY, not to an
/// epsilon: `w = m33 + m03 x + m13 y`, so a term of 5e-5 is `w = 1.1` at x = 2000 px, and a
/// point drawn at 1818 instead of 2000. The test [`affine_rect_about`] and `FrameStack::map`
/// make before they call the image of a rect a rect; a matrix built from translations,
/// scales, rotations and skews has exact zeros there. Without it a frame whose 2-D part is the
/// identity (or a translation) was painted in place, untilted, while its damage was "cannot be
/// placed".
#[allow(clippy::float_cmp)] // exact on purpose, see above
fn has_no_perspective(m: &[[f32; 4]; 4]) -> bool {
    m[0][3] == 0.0 && m[1][3] == 0.0 && (m[3][3] - 1.0).abs() < f32::EPSILON
}

/// The `(x, y)` offset of a matrix that only MOVES its content - a 2-D
/// translation, no scale, rotation, skew or perspective - else `None`.
#[must_use]
pub fn translation_2d(m: &[[f32; 4]; 4]) -> Option<(f32, f32)> {
    let moves_only = (m[0][0] - 1.0).abs() < IDENTITY_EPSILON
        && m[0][1].abs() < IDENTITY_EPSILON
        && m[1][0].abs() < IDENTITY_EPSILON
        && (m[1][1] - 1.0).abs() < IDENTITY_EPSILON
        && has_no_perspective(m);
    moves_only.then_some((m[3][0], m[3][1]))
}

// ============================================================================
// Retained-Mode Compositor — Layer Tree
// ============================================================================

/// Unique identifier for a compositing layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LayerId(pub u64);

/// Persistent compositor state across frames.
///
/// Holds a tree of `Layer`s, each with its own pixbuf. On incremental updates
/// only damaged layers are re-rendered, and scroll is handled by pixel-shift.
#[derive(Debug)]
pub struct CompositorState {
    /// What the ROOT layer is cleared to every frame: opaque white for an
    /// ordinary window, transparent black for a window whose background
    /// material is `Transparent` (the OS composites whatever the content
    /// leaves at alpha 0 - the desktop shows through a popup's rounded
    /// corners). Set through [`Self::set_clear_color`] before rendering.
    pub clear_color: [u8; 4],
    /// All layers keyed by ID.
    pub layers: HashMap<LayerId, Layer>,
    /// Root layer of the tree.
    pub root_layer: LayerId,
    /// Monotonic counter for generating unique `LayerIds`.
    next_layer_id: u64,
    /// Previous frame's per-node positions, used for damage computation.
    pub previous_positions: Vec<LogicalPosition>,
    /// Whether the log was told that a layer was asked for at a size that cannot be real
    /// ([`layer_pixel_size`]): said once for this compositor, not on every frame.
    said_impossible_layer_size: bool,
}

/// A single compositing layer with its own pixel buffer.
#[derive(Debug)]
pub struct Layer {
    pub id: LayerId,
    /// Persistent RGBA buffer for this layer's content.
    pub pixbuf: AzulPixmap,
    /// Position and size in parent layer coordinates.
    pub bounds: LogicalRect,
    /// Dirty regions that need re-rendering this frame.
    pub damage: Vec<LogicalRect>,
    /// Child layers in z-order (bottom to top).
    pub children: Vec<LayerId>,
    /// Current scroll offset (for scroll-frame layers).
    pub scroll_offset: (f32, f32),
    /// Intersection of the `PushClip` rects open around this layer's `Push*`
    /// in the display list — the parent-content-space window this layer must
    /// stay inside at composite time (an `overflow: hidden` or border-radius
    /// clip WRAPPING a nested layer; radii are ignored for layer clipping).
    /// `None` when nothing wraps the layer. Item-level clips inside one
    /// layer's own range are the rasterizer's clip stack, not this.
    /// Resolved by `render_layers` from `wrapping_clips`, each clip moved by
    /// the scroll frames IT sits in.
    pub static_clip: Option<LogicalRect>,
    /// Layer opacity (1.0 = fully opaque).
    pub opacity: f32,
    /// CSS filters applied at composite time. For a normal filter layer these
    /// are applied to the layer's OWN content; for a `backdrop-filter` layer
    /// (see `is_backdrop_filter`) they are instead applied to the already-
    /// composited backdrop pixels under the layer's bounds.
    pub filters: Vec<StyleFilter>,
    /// If true, `filters` apply to the backdrop (parent + earlier siblings
    /// already in `output`), not to this layer's own content.
    pub is_backdrop_filter: bool,
    /// CSS transform for this layer (the affine part, layer-local logical
    /// units; the translation is scaled to device pixels at composite time).
    pub transform: TransAffine,
    /// The PERSPECTIVE row of the layer's transform over its z = 0 plane
    /// (`[m03, m13, m33]` of the 4x4, logical units): `w = p0 x + p1 y + p2`.
    /// `[0, 0, 1]` for every affine transform. A `perspective() rotateX()`
    /// tilt lives here — the CPU path used to drop it and composite the
    /// affine part only (a tilted map rendered as a squashed rectangle).
    pub perspective_row: [f32; 3],
    /// Range of display list items [start, end) that render into this layer.
    pub display_list_range: (usize, usize),
    /// If this layer is a scroll frame, the scroll ID.
    pub scroll_id: Option<LocalScrollId>,
    /// Whether this layer needs re-compositing onto its parent.
    pub composite_dirty: bool,
    /// Whether the last render seeded the pixbuf with the parent's pixels
    /// under it (a plain layer, see `render_layers`). Such a layer already
    /// holds its backdrop, so it is copied over it, not blended.
    pub seeded_backdrop: bool,
    /// The point the layer's transform turns about, when it is not the
    /// layer's own origin: a reference frame's layer reaches past the frame's
    /// box to whatever its content paints, but turns about the box's origin.
    pub transform_origin: Option<LogicalPosition>,
    /// Frames between this layer and its parent layer that were NOT promoted
    /// to layers of their own: the page's scroll frame, which covers the
    /// whole window, and every moved reference frame (see
    /// `allocate_layers_from_display_list`). Their content is painted into
    /// the parent by the rasteriser, which moves it itself, so this layer has
    /// to be moved by them too: `inherited_offset` is their summed offset
    /// this frame.
    pub inherited_shifts: Vec<InPlaceShift>,
    /// The summed current offset of `inherited_shifts`, resolved by
    /// `render_layers` and applied wherever the layer is placed in its parent
    /// (the backdrop seed, the composite position).
    pub inherited_offset: (f32, f32),
    /// The `PushClip`s open around this layer's push that were opened inside
    /// its PARENT layer (one opened further out clips the parent, and with it
    /// this layer), each with the frames painted in place it was opened in -
    /// a subset of `inherited_shifts`. A clip opened before such a frame is
    /// in the space around the frame and does not scroll with it; one opened
    /// inside it does. Intersecting them as they stand in the list mixed the
    /// two spaces: a clipped box down a scrolled frame lost its lines (PIM6).
    pub wrapping_clips: Vec<(LogicalRect, Vec<InPlaceShift>)>,
}

/// A frame painted in place, inside its parent layer, that moves what it
/// paints: the rasteriser moves its content, and a layer opened inside it
/// is moved with it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InPlaceShift {
    /// A scroll frame, moved by its offset this frame.
    Scroll(LocalScrollId),
    /// A reference frame whose live matrix is this 2D translation.
    Translation(f32, f32),
}

impl InPlaceShift {
    /// The summed offset of `shifts` this frame, as a scroll offset: their
    /// content paints at its layout place less it.
    fn summed_offset(shifts: &[Self], scroll_offsets: &ScrollOffsetMap) -> (f32, f32) {
        shifts
            .iter()
            .map(|shift| match shift {
                Self::Scroll(id) => scroll_offsets.get(id).copied().unwrap_or((0.0, 0.0)),
                Self::Translation(tx, ty) => (-tx, -ty),
            })
            .fold((0.0, 0.0), |(x, y), (dx, dy)| (x + dx, y + dy))
    }
}

/// Widest or tallest a compositor layer may be, in device pixels.
///
/// Nothing a real layout produces comes close — this exists purely so that a
/// nonsense extent cannot become an allocation. Chosen to match the usual
/// maximum GPU texture dimension, so the CPU path refuses the same sizes the
/// GPU path could never hold either.
const MAX_LAYER_DIM: u32 = 16_384;

/// The device-pixel size of a layer's backing pixmap, or `(0, 0)` when the
/// layout handed us a size nothing could be drawn at.
///
/// # Why this is not just `as u32`
///
/// `f32 as u32` SATURATES in Rust. An infinite (or merely absurd) extent
/// silently becomes `u32::MAX`, and the caller then asks `AzulPixmap::new` for
/// `u32::MAX * height * 4` bytes — a ~900 GB `vec![255u8; _]` that macOS
/// overcommits, touches, and is then killed over. The failure looks nothing
/// like its cause: no panic, no allocation error, just a `SIGKILL` seconds
/// later with the memory sitting in swap.
///
/// # Why it is loud
///
/// A non-finite layer size is ALWAYS a layout bug — there is no legitimate way
/// to ask for an infinitely wide box. Clamping quietly would leave that bug in
/// place and merely stop it from killing the process, so this panics in debug
/// builds and warns once in release, naming the node so the layout that
/// produced it can be found. The clamp is the seatbelt, not the fix.
/// The DOM node a display-list item came from, for diagnostics only.
fn node_of(display_list: &DisplayList, index: usize) -> Option<azul_core::dom::NodeId> {
    display_list.node_mapping.get(index).and_then(|n| *n)
}

/// The pixel size of a layer of `size` logical px, clamped to what can be made. An impossible size
/// is reported to the log once, through `said` (the compositor's own note that it did).
fn layer_pixel_size(
    size: LogicalSize,
    dpi_factor: f32,
    node: Option<azul_core::dom::NodeId>,
    said: &mut bool,
) -> (u32, u32) {
    let dw = size.width * dpi_factor;
    let dh = size.height * dpi_factor;

    if !dw.is_finite() || !dh.is_finite() {
        report_impossible_layer_size(size, dpi_factor, node, "not finite", said);
        return (0, 0);
    }
    let over = dw.ceil() > MAX_LAYER_DIM as f32 || dh.ceil() > MAX_LAYER_DIM as f32;
    if over {
        report_impossible_layer_size(size, dpi_factor, node, "past MAX_LAYER_DIM", said);
    }
    let px = |v: f32| -> u32 {
        if v <= 0.0 {
            0
        } else {
            (v.ceil() as u32).min(MAX_LAYER_DIM)
        }
    };
    (px(dw), px(dh))
}

/// Say — once — that a layer was asked for at a size that cannot be real.
///
/// `debug_assert` rather than a hard panic so a release build still renders
/// (minus the offending layer) instead of dying on a bug the user cannot fix,
/// while every test and debug run stops exactly where the bad size was born.
fn report_impossible_layer_size(
    size: LogicalSize,
    dpi_factor: f32,
    node: Option<azul_core::dom::NodeId>,
    why: &str,
    said: &mut bool,
) {
    #[cfg(feature = "std")]
    if !core::mem::replace(said, true) {
        eprintln!(
            "[azul][compositor] layer for node {node:?} requested at {}x{} logical (dpi \
             {dpi_factor}) — {why}. This is a LAYOUT bug: no box has an infinite used size. \
             The layer is being skipped or clamped so the process survives; the wrong size is \
             still wrong.",
            size.width, size.height,
        );
    }
    #[cfg(not(feature = "std"))]
    let _ = said;
    // Not under `cfg(test)`: this module's own tests feed the guard infinities
    // on purpose to prove it holds, and they must assert on the RESULT rather
    // than die inside the thing they are testing.
    #[cfg(not(test))]
    debug_assert!(
        false,
        "compositor: layer for node {node:?} at {}x{} logical (dpi {dpi_factor}) is {why}",
        size.width, size.height,
    );
}

/// The `w × h` device-pixel window of `parent` whose top-left sits at
/// (`ox`, `oy`) in the parent's pixel space, as RGBA bytes; pixels outside
/// the parent are transparent black.
///
/// The backdrop a plain child layer is
/// seeded with (see `render_layers`).
#[allow(
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation
)] // bounded pixel/coord cast
fn backdrop_under(parent: &AzulPixmap, ox: i32, oy: i32, w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
    let pw = parent.width as i32;
    let ph = parent.height as i32;
    let src = parent.data();
    for y in 0..h as i32 {
        let py = oy.saturating_add(y);
        if py < 0 || py >= ph {
            continue;
        }
        // Overlap of [ox, ox + w) with [0, pw).
        let x0 = ox.max(0);
        let x1 = ox.saturating_add(w as i32).min(pw);
        if x1 <= x0 {
            continue;
        }
        let src_start = ((py * pw + x0) as usize) * 4;
        let src_end = ((py * pw + x1) as usize) * 4;
        let dst_start = ((y * w as i32) + (x0 - ox)) as usize * 4;
        let len = src_end - src_start;
        out[dst_start..dst_start + len].copy_from_slice(&src[src_start..src_end]);
    }
    out
}

/// Reason a layer was created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerReason {
    /// Root layer (always exists).
    Root,
    /// Created for a `PushScrollFrame`.
    ScrollFrame,
    /// Created for a `PushFilter` containing blur.
    BlurFilter,
    /// Created for a `PushOpacity` with opacity < 1.0.
    Opacity,
    /// Created for a `PushReferenceFrame` whose matrix is not a translation.
    Transform,
}

/// Plain rect intersection; a disjoint pair yields a ZERO-SIZED rect (clip
/// to nothing).
fn intersect_logical_rects(a: LogicalRect, b: LogicalRect) -> LogicalRect {
    let x0 = a.origin.x.max(b.origin.x);
    let y0 = a.origin.y.max(b.origin.y);
    let x1 = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
    let y1 = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
    LogicalRect {
        origin: LogicalPosition { x: x0, y: y0 },
        size: LogicalSize {
            width: (x1 - x0).max(0.0),
            height: (y1 - y0).max(0.0),
        },
    }
}

impl CompositorState {
    /// Create a new compositor with a root layer sized to the viewport.
    #[allow(clippy::cast_precision_loss)] // bounded pixel/coord/colour/glyph cast
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let root_id = LayerId(0);
        // The ROOT layer is the canvas: start it OPAQUE WHITE (the base a
        // full repaint clears to), never zeroed transparent black. The
        // colorimetric LCD text blend reads destination pixels, so any
        // path that touches the root pixbuf before the first
        // render_layers (which re-fills it per frame) must find the same
        // base a fresh repaint would. Effect layers (opacity / filter /
        // transform) stay transparent — they composite; a PLAIN layer is
        // seeded with its parent's backdrop in `render_layers`.
        let mut root_layer = Layer::new(
            root_id,
            LogicalRect {
                origin: LogicalPosition::zero(),
                size: LogicalSize {
                    width: width as f32,
                    height: height as f32,
                },
            },
            width,
            height,
        );
        root_layer.pixbuf.fill(255, 255, 255, 255);
        let mut layers = HashMap::new();
        layers.insert(root_id, root_layer);
        Self {
            clear_color: [255, 255, 255, 255],
            layers,
            root_layer: root_id,
            next_layer_id: 1,
            previous_positions: Vec::new(),
            said_impossible_layer_size: false,
        }
    }

    /// Allocate a new unique layer ID.
    pub const fn alloc_layer_id(&mut self) -> LayerId {
        let id = LayerId(self.next_layer_id);
        self.next_layer_id += 1;
        id
    }

    /// Read-only peek at the next layer ID counter (for leak probes).
    #[must_use]
    pub const fn next_layer_id_peek(&self) -> u64 {
        self.next_layer_id
    }

    /// Walk the display list and create layers for scroll frames, filters, opacity, transforms.
    /// Returns a mapping from display-list item index to the `LayerId` it should render into.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
    #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine (one branch per case)
    /// # Panics
    ///
    /// Panics if the internal layer stack underflows (a malformed display list).
    // single-pass walk over the full display-list opcode set; splitting it would
    // only scatter the shared layer-stack state across helpers
    #[allow(clippy::cognitive_complexity)]
    pub fn allocate_layers_from_display_list(
        &mut self,
        display_list: &DisplayList,
        dpi_factor: f32,
        live_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
        live_opacities: &HashMap<usize, f32>,
    ) {
        // Remove all non-root layers from previous frame
        let root_id = self.root_layer;
        self.layers.retain(|id, _| *id == root_id);
        if let Some(root) = self.layers.get_mut(&root_id) {
            root.children.clear();
            root.damage.clear();
            root.display_list_range = (0, display_list.items.len());
            root.composite_dirty = true;
        }

        let mut layer_stack: Vec<LayerId> = vec![root_id];
        // The `PushClip`s open at each point of the walk. A layer created
        // inside them is windowed by their intersection at composite time —
        // the layer-boundary half of clip chaining (the rasterizer's clip
        // stack handles items inside one layer).
        // Each with the number of frames painted in place open at its push
        // (`in_place_frames`), and every layer with the clip-stack depth at
        // its push: what wraps a layer is what was opened inside its parent
        // (`Layer::wrapping_clips`).
        let mut clip_stack: Vec<(LogicalRect, usize)> = Vec::new();
        // Whether each open `PushClip` rounds its corners. A layer is
        // composited through rectangles only, while the rasteriser rounds a
        // clip's corners in place: a group inside a rounded clip is painted in
        // place, or its content shows square in the clip's corners.
        let mut rounded_clips: Vec<bool> = Vec::new();
        let mut clip_base_of: HashMap<LayerId, usize> = HashMap::new();
        // One entry per open `PushReferenceFrame`, recording how it was placed,
        // so `PopReferenceFrame` pops exactly what was pushed.
        let mut ref_frame_placed: Vec<FramePlacement> = Vec::new();
        // Same recorded pairing for opacity groups: the pop arm used to decide
        // by VALUE-testing the top layer (`opacity < 1.0`), which mispairs the
        // moment a group's effective opacity passes through exactly 1.0 —
        // reachable every time an enter fade completes.
        let mut opacity_promoted: Vec<bool> = Vec::new();
        // Same recorded pairing for scroll frames and filters: a push that
        // allocates no layer (zero-sized or EMPTY range) must not let its
        // pop remove the parent from the stack.
        let mut scroll_promoted: Vec<bool> = Vec::new();
        let mut filter_promoted: Vec<bool> = Vec::new();
        // Whether each open `PushBackdropFilter` opened a layer: its pop closes that layer and
        // no other (A1-42).
        let mut backdrop_promoted: Vec<bool> = Vec::new();
        // The scroll frames painted IN PLACE rather than promoted (see the
        // `PushScrollFrame` arm), each with the `layer_stack` depth it was
        // opened at. The rasteriser moves their content inside the parent
        // layer by their offsets; a layer opened directly inside one has to
        // move by the same offset, which it inherits (`Layer::inherited_shifts`).
        // A moved reference frame is one of them, too.
        let mut in_place_frames: Vec<(InPlaceShift, usize)> = Vec::new();
        // The root layer's extent, in device pixels (`CompositorState::new`).
        let root_size = self.layers.get(&root_id).map(|root| root.bounds.size);
        // Scroll ids pushed more than once: SPLIT frames. The display list
        // closes a frame around a box painted outside it and reopens it
        // after (`DisplayListGenerator::enter_scroll_chain`). As a layer per
        // push, each half would be composited over everything its parent
        // layer paints - the box between the halves included, which the list
        // paints ON TOP of the first half - so a split frame is painted in
        // place, like the page's, and its content keeps list order.
        let mut pushes_per_id: HashMap<LocalScrollId, usize> = HashMap::new();
        for item in &display_list.items {
            if let DisplayListItem::PushScrollFrame { scroll_id, .. } = item {
                *pushes_per_id.entry(*scroll_id).or_insert(0) += 1;
            }
        }
        // The scroll and reference frames open at each point of the walk,
        // promoted or not, outermost first - where a group's pixels can land
        // once the walk is outside them (`painted_over_later`).
        let mut open_groups: Vec<OpenGroup> = Vec::new();
        // A layer is composited after ALL of its parent's own items. A group
        // the parent paints something over LATER is therefore painted in
        // place, where list order is paint order (scroll frames, opacity and
        // reference frames are exact in place; blur and backdrop filters
        // need a layer and keep it).
        let painted_over = |layer_stack: &[LayerId],
                            layers: &HashMap<LayerId, Layer>,
                            end: usize,
                            extent: Option<LogicalRect>,
                            open_groups: &[OpenGroup]| {
            let parent_end = layer_stack
                .last()
                .and_then(|id| layers.get(id))
                .map_or(display_list.items.len(), |p| p.display_list_range.1);
            painted_over_later(
                display_list,
                end,
                parent_end,
                extent.unwrap_or(UNBOUNDED),
                open_groups,
                live_transforms,
            )
        };
        let mut i = 0;

        while i < display_list.items.len() {
            let depth_before = layer_stack.len();
            // A turned frame painted in place is open (`FramePlacement::Turned`).
            // The rasteriser paints what it holds into a surface of its own and
            // turns that; a layer opened inside it is composited into ITS
            // parent layer, around the frame and without the turn - so the
            // child of a turned box came out axis-aligned and clipped by the
            // box's unturned clip when the box itself was painted over later
            // and the child was not (LANE-AZ-1: seed 25, 261 px). A group
            // inside such a frame is painted in place with it, where the
            // rasteriser turns it exactly: a scroll frame, an opacity group,
            // a reference frame. A blur or a backdrop filter has no in-place
            // painting (the rasteriser skips them) and keeps its layer, which
            // is still composited without the turn - the one case left.
            let inside_turned_frame = ref_frame_placed.contains(&FramePlacement::Turned);
            match &display_list.items[i] {
                DisplayListItem::PushScrollFrame {
                    clip_bounds,
                    content_size,
                    scroll_id,
                    ..
                } => {
                    let bounds = *clip_bounds.inner();
                    let (pw, ph) =
                        layer_pixel_size(bounds.size, dpi_factor, node_of(display_list, i), &mut self.said_impossible_layer_size);
                    // Find the matching PopScrollFrame FIRST: an EMPTY frame
                    // (every empty TextInput's value <p>) must not allocate a
                    // layer at all. Its pixbuf was never seeded, cleared or
                    // rendered (render_layers skips empty ranges), yet
                    // composite still blitted the never-initialized OPAQUE
                    // WHITE buffer over the parent - erasing the placeholder
                    // text under it on every fully-layered draw (the first
                    // frame; damage repaints are flat, which healed it).
                    let end = find_matching_pop(&display_list.items, i, MatchKind::ScrollFrame);
                    // A frame that covers the WHOLE ROOT - the PAGE's, whose
                    // scrollport is the window (CSS Overflow 3 §3.3) - is
                    // painted in place, not promoted. A layer is composited
                    // OVER everything its parent paints, and what the root
                    // paints after the page's frame is the viewport's
                    // scrollbar: promoted, the page buried its own bar
                    // wherever it is opaque. In place, the rasteriser applies
                    // the frame's offset itself (`render_single_item`) and
                    // the bar stays on top, in display-list order; a window-
                    // sized frame has nothing to window anyway.
                    let covers_root = root_size.is_some_and(|root| {
                        bounds.origin.x <= 0.0
                            && bounds.origin.y <= 0.0
                            && (bounds.origin.x + bounds.size.width) * dpi_factor
                                >= root.width - 1.0
                            && (bounds.origin.y + bounds.size.height) * dpi_factor
                                >= root.height - 1.0
                    });
                    let split = pushes_per_id.get(scroll_id).is_some_and(|n| *n > 1);
                    let created = !covers_root
                        && !split
                        && !rounded_clips.contains(&true)
                        && !inside_turned_frame
                        && pw > 0
                        && ph > 0
                        && end > i + 1
                        && !painted_over(
                            layer_stack.as_slice(),
                            &self.layers,
                            end,
                            Some(bounds),
                            open_groups.as_slice(),
                        );
                    open_groups.push(OpenGroup::Frame(bounds));
                    scroll_promoted.push(created);
                    if !created {
                        in_place_frames.push((InPlaceShift::Scroll(*scroll_id), layer_stack.len()));
                    }
                    if created {
                        let new_id = self.alloc_layer_id();
                        let mut layer = Layer::new(new_id, bounds, pw, ph);
                        layer.scroll_id = Some(*scroll_id);
                        layer.display_list_range = (i + 1, end);
                        self.layers.insert(new_id, layer);
                        // Add as child of current parent
                        let parent_id = *layer_stack.last().unwrap();
                        if let Some(parent) = self.layers.get_mut(&parent_id) {
                            parent.children.push(new_id);
                        }
                        layer_stack.push(new_id);
                    }
                }
                DisplayListItem::PopScrollFrame => {
                    if let Some(at) = open_groups
                        .iter()
                        .rposition(|g| matches!(g, OpenGroup::Frame(_)))
                    {
                        open_groups.truncate(at);
                    }
                    // Pair by recorded decision (see PopOpacity): a frame that
                    // allocated no layer must not pop its parent.
                    match scroll_promoted.pop() {
                        Some(true) => {
                            if layer_stack.len() > 1 {
                                layer_stack.pop();
                            }
                        }
                        Some(false) => {
                            in_place_frames.pop();
                        }
                        None => {}
                    }
                }
                DisplayListItem::PushOpacity {
                    bounds,
                    opacity,
                    opacity_key,
                    mix_blend_mode,
                } => {
                    // The LIVE value wins over the baked one — an enter/exit
                    // fade republishes its opacity every tick without the list
                    // being rebuilt, exactly like animated transforms. The
                    // baked value is only the fallback for an unkeyed (plain
                    // CSS opacity) group.
                    let effective = opacity_key
                        .and_then(|k| live_opacities.get(&k.id).copied())
                        .unwrap_or(*opacity);
                    let b = *bounds.inner();
                    let (pw, ph) = layer_pixel_size(b.size, dpi_factor, node_of(display_list, i), &mut self.said_impossible_layer_size);
                    let end = find_matching_pop(&display_list.items, i, MatchKind::Opacity);
                    // A group that blends (`mix-blend-mode`) stays in its
                    // parent: the rasteriser blends it there onto the pixels
                    // below it, which a layer of its own does not hold.
                    let promote = effective < 1.0
                        && *mix_blend_mode
                            == azul_css::props::style::effects::StyleMixBlendMode::Normal
                        && !rounded_clips.contains(&true)
                        && !inside_turned_frame
                        && pw > 0
                        && ph > 0
                        && end > i + 1
                        && !painted_over(
                            layer_stack.as_slice(),
                            &self.layers,
                            end,
                            Some(b),
                            open_groups.as_slice(),
                        );
                    opacity_promoted.push(promote);
                    if promote {
                        let new_id = self.alloc_layer_id();
                        let mut layer = Layer::new(new_id, b, pw, ph);
                        layer.opacity = effective;
                        layer.display_list_range = (i + 1, end);
                        self.layers.insert(new_id, layer);
                        let parent_id = *layer_stack.last().unwrap();
                        if let Some(parent) = self.layers.get_mut(&parent_id) {
                            parent.children.push(new_id);
                        }
                        layer_stack.push(new_id);
                    }
                }
                DisplayListItem::PopOpacity => {
                    // Pair by RECORDED DECISION, never by value-testing the top
                    // layer — the same fix `PopReferenceFrame` got: an opacity
                    // group whose live value has reached exactly 1.0 (a settled
                    // fade) allocated nothing, and a value test would pop its
                    // PARENT instead.
                    if opacity_promoted.pop() == Some(true) && layer_stack.len() > 1 {
                        layer_stack.pop();
                    }
                }
                DisplayListItem::PushFilter { bounds, filters } => {
                    // A layer for every list the flat walk does not apply itself
                    // (`filters_need_a_layer`: anything but `flood()` / `composite()`), not
                    // for a blur alone: a group with `grayscale()`, `brightness()`,
                    // `opacity()` ... and no blur sent the full repaint here
                    // (`full_repaint_needs_layers`), got no layer and was painted
                    // unfiltered (A1-38).
                    let needs_layer = filters_need_a_layer(filters);
                    let (pw, ph) = if needs_layer {
                        layer_pixel_size(bounds.inner().size, dpi_factor, node_of(display_list, i), &mut self.said_impossible_layer_size)
                    } else {
                        (0, 0)
                    };
                    let end = find_matching_pop(&display_list.items, i, MatchKind::Filter);
                    let promote = needs_layer && pw > 0 && ph > 0 && end > i + 1;
                    filter_promoted.push(promote);
                    if promote {
                        let b = *bounds.inner();
                        let new_id = self.alloc_layer_id();
                        let mut layer = Layer::new(new_id, b, pw, ph);
                        layer.filters.clone_from(filters);
                        layer.display_list_range = (i + 1, end);
                        self.layers.insert(new_id, layer);
                        let parent_id = *layer_stack.last().unwrap();
                        if let Some(parent) = self.layers.get_mut(&parent_id) {
                            parent.children.push(new_id);
                        }
                        layer_stack.push(new_id);
                    }
                }
                DisplayListItem::PopFilter => {
                    // Recorded pairing (see PopOpacity) - the old value test
                    // on the top layer's filters mispaired nested groups.
                    if filter_promoted.pop() == Some(true) && layer_stack.len() > 1 {
                        layer_stack.pop();
                    }
                }
                DisplayListItem::PushReferenceFrame {
                    transform_key,
                    initial_transform,
                    bounds,
                } => {
                    // `initial_transform` is the matrix as of display-list BUILD
                    // time. A GPU-animated transform (drag, CSS transition, or a
                    // diff-driven FLIP) is republished every frame WITHOUT the
                    // list being rebuilt, so the live value is authoritative and
                    // the baked one is only the fallback for a key nothing has
                    // published. Reading the baked matrix here is what made
                    // engine-driven transitions invisible: a FLIP starts at
                    // identity, so no layer was promoted, and the per-item walk
                    // does not apply transforms at all — it only maintains a
                    // stack that the layer path consumes.
                    let m = live_transforms
                        .get(&transform_key.id)
                        .map_or(&initial_transform.m, |t| &t.m);
                    let is_identity = is_identity_2d(m);
                    // A moved frame is a stacking context, not an isolated
                    // group (CSS Transforms 1): the rasteriser paints its
                    // content in place, moved, blending each item straight
                    // onto what lies below. A layer would blend the content
                    // into its own pixels first and those over the parent
                    // after, rounding once more where the content overlaps
                    // itself (a shadow under a rounded edge).
                    let translation = if is_identity { None } else { translation_2d(m) };
                    // Record the decision so the matching pop can be exact.
                    let end = display_list
                        .frame_index()
                        .end_of(i)
                        .unwrap_or(display_list.items.len());
                    // Where the layer's pixels land: what the frame paints
                    // (the layer's extent) through the matrix about the
                    // frame's origin.
                    let live = azul_core::transform::ComputedTransform3D { m: *m };
                    let origin = bounds.inner().origin;
                    // (With the frames inside it where their live matrices paint them, A1-60.)
                    let extent = device_pixel_box(
                        display_list
                            .frame_index()
                            .extent_with(&display_list.items, i, live_transforms)
                            .or_else(|| reference_frame_extent(display_list, i))
                            .unwrap_or_else(|| *bounds.inner()),
                        dpi_factor,
                    );
                    let promote = !is_identity
                        && translation.is_none()
                        && !rounded_clips.contains(&true)
                        && !inside_turned_frame
                        && end > i + 1
                        && !painted_over(
                            layer_stack.as_slice(),
                            &self.layers,
                            end,
                            affine_rect_about(&live, origin, extent),
                            open_groups.as_slice(),
                        );
                    open_groups.push(OpenGroup::Transform(
                        (!is_identity).then_some((live, origin)),
                    ));
                    ref_frame_placed.push(match translation {
                        _ if promote => FramePlacement::Promoted,
                        Some((tx, ty)) => {
                            in_place_frames
                                .push((InPlaceShift::Translation(tx, ty), layer_stack.len()));
                            FramePlacement::Moved
                        }
                        None if is_identity => FramePlacement::InPlace,
                        None => FramePlacement::Turned,
                    });
                    if promote {
                        let (pw, ph) =
                            layer_pixel_size(extent.size, dpi_factor, node_of(display_list, i), &mut self.said_impossible_layer_size);
                        let (pw, ph) = (pw.max(1), ph.max(1));
                        let new_id = self.alloc_layer_id();
                        let mut layer = Layer::new(new_id, extent, pw, ph);
                        layer.transform_origin = Some(origin);
                        layer.transform = TransAffine::new_custom(
                            f64::from(m[0][0]),
                            f64::from(m[0][1]),
                            f64::from(m[1][0]),
                            f64::from(m[1][1]),
                            f64::from(m[3][0]),
                            f64::from(m[3][1]),
                        );
                        layer.perspective_row = [m[0][3], m[1][3], m[3][3]];
                        layer.display_list_range = (i + 1, end);
                        self.layers.insert(new_id, layer);
                        let parent_id = *layer_stack.last().unwrap();
                        if let Some(parent) = self.layers.get_mut(&parent_id) {
                            parent.children.push(new_id);
                        }
                        layer_stack.push(new_id);
                    }
                }
                DisplayListItem::PopReferenceFrame => {
                    if let Some(at) = open_groups
                        .iter()
                        .rposition(|g| matches!(g, OpenGroup::Transform(_)))
                    {
                        open_groups.truncate(at);
                    }
                    // Pair with the push by RECORDED DECISION, never by asking
                    // whether the top layer's transform looks non-identity: an
                    // identity frame nested inside a moved one allocates
                    // nothing, and a value test would then pop the PARENT and
                    // composite everything after it into the wrong layer. A FLIP
                    // sits at identity both at rest and at the instant it
                    // settles, so that mispairing is reachable in ordinary
                    // playback rather than only from a hand-built list.
                    match ref_frame_placed.pop() {
                        Some(FramePlacement::Promoted) => {
                            if layer_stack.len() > 1 {
                                layer_stack.pop();
                            }
                        }
                        Some(FramePlacement::Moved) => {
                            in_place_frames.pop();
                        }
                        Some(FramePlacement::InPlace | FramePlacement::Turned) | None => {}
                    }
                }
                // `backdrop-filter` (superplan g4): allocate a layer mirroring
                // PushFilter, but tagged `is_backdrop_filter` so the compositor
                // applies the filter to the *backdrop* (parent + earlier siblings
                // already in `output`) rather than to the layer's own content.
                // The compositing side reads back the `output` region under the
                // layer bounds and runs `apply_layer_filters` on it before
                // blitting the content (see `composite_layer_recursive`).
                DisplayListItem::PushBackdropFilter { bounds, filters } => {
                    let b = *bounds.inner();
                    let (pw, ph) = layer_pixel_size(b.size, dpi_factor, node_of(display_list, i), &mut self.said_impossible_layer_size);
                    let promote = pw > 0 && ph > 0 && !filters.is_empty();
                    backdrop_promoted.push(promote);
                    if promote {
                        let new_id = self.alloc_layer_id();
                        let mut layer = Layer::new(new_id, b, pw, ph);
                        layer.filters.clone_from(filters);
                        layer.is_backdrop_filter = true;
                        // The layer's OWN content may be empty (e.g. an empty
                        // div with only `backdrop-filter`). render_layers skips
                        // empty display-list ranges, leaving the Layer::new
                        // opaque-white pixbuf, which would then be blitted over
                        // (and wipe) the filtered backdrop. Start transparent so
                        // an empty backdrop-filter element shows the backdrop.
                        layer.pixbuf.fill(0, 0, 0, 0);
                        let end =
                            find_matching_pop(&display_list.items, i, MatchKind::BackdropFilter);
                        layer.display_list_range = (i + 1, end);
                        self.layers.insert(new_id, layer);
                        let parent_id = *layer_stack.last().unwrap();
                        if let Some(parent) = self.layers.get_mut(&parent_id) {
                            parent.children.push(new_id);
                        }
                        layer_stack.push(new_id);
                    }
                }
                DisplayListItem::PopBackdropFilter => {
                    // Paired by the RECORDED decision, like `PopOpacity` and `PopFilter`: a
                    // test of the top layer's kind popped the layer of an OUTER backdrop
                    // filter for an inner one that had opened none (no size, no filters),
                    // and what the outer group opened after it was painted twice.
                    if backdrop_promoted.pop() == Some(true) && layer_stack.len() > 1 {
                        layer_stack.pop();
                    }
                }
                // `text-shadow` (Push/PopTextShadow) is a text-rasterization
                // concern, not a layer boundary, so it is handled in
                // `render_single_item`, not here.
                DisplayListItem::PushClip {
                    bounds,
                    border_radius,
                } => {
                    clip_stack.push((*bounds.inner(), in_place_frames.len()));
                    rounded_clips.push(!border_radius.is_zero());
                }
                DisplayListItem::PopClip => {
                    clip_stack.pop();
                    rounded_clips.pop();
                }
                _ => {}
            }
            // A layer this item opened sits inside every frame painted in
            // place since its parent layer was entered: it moves with them.
            // The clips opened inside the parent wrap it, each moving with
            // the frames it was opened in.
            if layer_stack.len() > depth_before {
                let inherited: Vec<InPlaceShift> = in_place_frames
                    .iter()
                    .filter(|(_, depth)| *depth == depth_before)
                    .map(|(id, _)| *id)
                    .collect();
                let parent_base = layer_stack
                    .len()
                    .checked_sub(2)
                    .and_then(|at| layer_stack.get(at))
                    .and_then(|parent| clip_base_of.get(parent))
                    .copied()
                    .unwrap_or(0);
                let wrapping: Vec<(LogicalRect, Vec<InPlaceShift>)> = clip_stack
                    .get(parent_base..)
                    .unwrap_or(&[])
                    .iter()
                    .map(|(rect, open)| {
                        let frames = in_place_frames
                            .iter()
                            .take(*open)
                            .filter(|(_, depth)| *depth == depth_before)
                            .map(|(id, _)| *id)
                            .collect();
                        (*rect, frames)
                    })
                    .collect();
                if let Some(id) = layer_stack.last().copied() {
                    clip_base_of.insert(id, clip_stack.len());
                    if let Some(layer) = self.layers.get_mut(&id) {
                        layer.inherited_shifts = inherited;
                        layer.wrapping_clips = wrapping;
                    }
                }
            }
            i += 1;
        }
    }

    /// Compute damage rects from dirty node sets and old/new positions.
    pub fn compute_damage(
        &mut self,
        dirty_nodes: &std::collections::BTreeSet<usize>,
        old_positions: &[LogicalPosition],
        new_positions: &[LogicalPosition],
        calculated_rects: &[LogicalRect],
    ) {
        if dirty_nodes.is_empty() {
            return;
        }

        let mut damage_rects = Vec::new();
        for &node_idx in dirty_nodes {
            // Old bounds
            if node_idx < old_positions.len() && node_idx < calculated_rects.len() {
                let old_rect = LogicalRect {
                    origin: old_positions[node_idx],
                    size: calculated_rects[node_idx].size,
                };
                damage_rects.push(old_rect);
            }
            // New bounds
            if node_idx < new_positions.len() && node_idx < calculated_rects.len() {
                let new_rect = LogicalRect {
                    origin: new_positions[node_idx],
                    size: calculated_rects[node_idx].size,
                };
                damage_rects.push(new_rect);
            }
        }

        // Distribute damage rects to affected layers
        for layer in self.layers.values_mut() {
            for damage in &damage_rects {
                if let Some(intersection) = rect_intersection(&layer.bounds, damage) {
                    layer.damage.push(intersection);
                    layer.composite_dirty = true;
                }
            }
        }
    }

    /// Render display list items into their respective layer pixbufs.
    /// # Panics
    ///
    /// Panics if a referenced layer id is not present in the layer map.
    /// # Errors
    ///
    /// Returns an error string if the layers cannot be composited.
    pub fn render_layers(
        &mut self,
        display_list: &DisplayList,
        dpi_factor: f32,
        renderer_resources: &RendererResources,
        font_manager: &FontManager<FontRef>,
        glyph_cache: &mut GlyphCache,
        render_state: &CpuRenderState,
    ) -> Result<(), String> {
        let scroll_offsets = &render_state.scroll_offsets;

        // PARENT-FIRST ORDER. A plain scroll-frame layer is seeded with its
        // parent's already-rendered pixels below, so the parent must have
        // rendered first; `self.layers` is a HashMap and iterates in no
        // order. Walk the tree from the root (children in z-order) and
        // remember each layer's parent.
        let mut order: Vec<LayerId> = Vec::with_capacity(self.layers.len());
        let mut parent_of: HashMap<LayerId, LayerId> = HashMap::new();
        let mut stack: Vec<LayerId> = vec![self.root_layer];
        while let Some(id) = stack.pop() {
            order.push(id);
            if let Some(layer) = self.layers.get(&id) {
                for child in layer.children.iter().rev() {
                    parent_of.insert(*child, id);
                    stack.push(*child);
                }
            }
        }
        // A layer unreachable from the root cannot exist after
        // `allocate_layers_from_display_list`, but render it rather than
        // drop it if it ever does.
        // (Reached layers are the root and every key of `parent_of`: asked of the map, not of
        // the list of all layers once per layer.)
        for id in self.layers.keys() {
            if *id != self.root_layer && !parent_of.contains_key(id) {
                order.push(*id);
            }
        }

        // Collect layer IDs, ranges, bounds, scroll_id and child ranges.
        let layer_ranges: Vec<(
            LayerId,
            (usize, usize),
            LogicalRect,
            Option<LocalScrollId>,
            Vec<(usize, usize)>,
        )> = order
            .iter()
            .filter_map(|id| self.layers.get(id).map(|layer| (id, layer)))
            .map(|(id, layer)| {
                // Ranges of this layer's DIRECT children (nested scroll frames /
                // opacity / transform groups). They render into their own
                // pixbufs, so they must be skipped when rendering this layer's
                // range (which, for the root, spans the whole display list).
                let child_ranges: Vec<(usize, usize)> = layer
                    .children
                    .iter()
                    .filter_map(|cid| self.layers.get(cid).map(|c| c.display_list_range))
                    .collect();
                (
                    *id,
                    layer.display_list_range,
                    layer.bounds,
                    layer.scroll_id,
                    child_ranges,
                )
            })
            .collect();

        #[cfg(feature = "std")]
        if render_state.switches.map_debug {
            for (id, range, bounds, scroll_id, child_ranges) in &layer_ranges {
                std::eprintln!(
                    "[cpu-layer] render id={:?} range={:?} bounds={:?} scroll={:?} skip={:?} \
                     (dl_len={})",
                    id,
                    range,
                    bounds,
                    scroll_id,
                    child_ranges,
                    display_list.items.len()
                );
            }
        }

        for (layer_id, range, layer_bounds, scroll_id, child_ranges) in &layer_ranges {
            let (start, end) = *range;
            // An empty range still needs the CLEAR/SEED below: a pixbuf
            // starts opaque white and composite blits it regardless. The
            // allocator no longer creates empty-range layers, but any other
            // source of one must be an identity patch, not a white bar.
            let has_items = start < end && start < display_list.items.len();

            // This layer's scroll offset (0 for non-scroll layers). Content inside
            // a scroll frame is at absolute coords; the renderer draws at
            // `pos - seed`, so folding the scroll offset into the seed shifts the
            // frame's content within its own pixbuf. composite_frame blits the
            // pixbuf back at `layer.bounds.origin` (NOT scroll_offset), so applying
            // it here is the single place — no double offset. (Without this, a full
            // repaint while scrolled drew content at offset 0.)
            let soff = scroll_id
                .and_then(|id| scroll_offsets.get(&id).copied())
                .unwrap_or((0.0, 0.0));

            // The offset of the frames painted IN PLACE around this layer (the
            // page's): the rasteriser moved the parent's content by it, so the
            // layer is placed by it too - see `Layer::inherited_shifts`.
            let inherited = self.layers.get(layer_id).map_or((0.0, 0.0), |l| {
                InPlaceShift::summed_offset(&l.inherited_shifts, scroll_offsets)
            });

            // THE BACKDROP A LAYER'S CONTENT IS DRAWN OVER.
            //
            // A plain layer — opacity 1, no filter, identity transform; in
            // practice every scroll frame — is composited by a verbatim
            // copy of its opaque pixels and a blend of the rest, so the
            // pixels it did not paint must already BE the parent's pixels.
            // They used to be transparent black, and the LCD text sweep
            // blends per stripe against whatever is in the destination
            // row, then forces the pixel opaque: every glyph inside a scroll
            // frame without a local background got dark RGB fringes blended
            // against black — the "ghosted subtitle on the first draw"
            // (the first frame is the only routinely layered render; later
            // repaints are flat and silently fixed it). Seed such a layer
            // with the parent's pixels under its bounds instead. Where the
            // layer paints nothing the composite is a no-op, where it
            // paints the blend sees the true backdrop — full == flat.
            //
            // Opacity / filter / transform layers keep the transparent clear:
            // their content must be composited through the effect.
            let seed_from_parent = *layer_id != self.root_layer
                && self.layers.get(layer_id).is_some_and(|l| {
                    l.opacity >= 1.0
                        && l.filters.is_empty()
                        && !l.is_backdrop_filter
                        && l.transform.is_identity(IDENTITY_EPSILON_F64)
                });
            let seed: Option<Vec<u8>> = if seed_from_parent {
                let (w, h) = self
                    .layers
                    .get(layer_id)
                    .map_or((0, 0), |l| (l.pixbuf.width, l.pixbuf.height));
                // Child-local (0, 0) lands at `bounds.origin` in the parent's
                // pixel space — the same placement `composite_layer_recursive`
                // uses for an untransformed layer.
                // The parent's pixbuf holds the parent's CONTENT: its (0,0)
                // is the parent's origin plus its scroll offset in window
                // space (items render at `pos - origin - soff`). Sample the
                // backdrop in THAT space — absolute coordinates grabbed the
                // wrong patch for any layer nested in a non-root layer.
                parent_of
                    .get(layer_id)
                    .and_then(|pid| self.layers.get(pid))
                    .map(|parent| {
                        let psoff = parent
                            .scroll_id
                            .and_then(|id| scroll_offsets.get(&id).copied())
                            .unwrap_or((0.0, 0.0));
                        let ox = ((layer_bounds.origin.x
                            - inherited.0
                            - parent.bounds.origin.x
                            - psoff.0)
                            * dpi_factor)
                            .round() as i32;
                        let oy = ((layer_bounds.origin.y
                            - inherited.1
                            - parent.bounds.origin.y
                            - psoff.1)
                            * dpi_factor)
                            .round() as i32;
                        backdrop_under(&parent.pixbuf, ox, oy, w, h)
                    })
            } else {
                None
            };

            // A layer is blended into the pixels below at its composite when its opacity or
            // one of a layer around it is under 1.
            let blended = {
                let mut at = Some(*layer_id);
                let mut blended = false;
                while let Some(id) = at {
                    if self.layers.get(&id).is_some_and(|l| l.opacity < 1.0) {
                        blended = true;
                        break;
                    }
                    at = parent_of.get(&id).copied();
                }
                blended
            };

            let layer = self.layers.get_mut(layer_id).unwrap();
            layer.scroll_offset = soff;
            layer.inherited_offset = inherited;
            // Each wrapping clip where it IS this frame: moved by the frames
            // painted in place that it was opened in.
            layer.static_clip = layer
                .wrapping_clips
                .iter()
                .map(|(rect, frames)| {
                    let (dx, dy) = InPlaceShift::summed_offset(frames, scroll_offsets);
                    LogicalRect::new(
                        LogicalPosition::new(rect.origin.x - dx, rect.origin.y - dy),
                        rect.size,
                    )
                })
                .reduce(intersect_logical_rects);

            // Clear the layer pixbuf: the clear colour (white; transparent
            // for a transparent window) for the root, the parent's backdrop
            // for a plain layer, transparent for an effect layer.
            layer.seeded_backdrop = false;
            if *layer_id == self.root_layer {
                let [r, g, b, a] = self.clear_color;
                layer.pixbuf.fill(r, g, b, a);
            } else if let Some(seed) = seed.filter(|s| s.len() == layer.pixbuf.data().len()) {
                layer.pixbuf.data_mut().copy_from_slice(&seed);
                layer.seeded_backdrop = true;
            } else {
                layer.pixbuf.fill(0, 0, 0, 0);
            }

            // Seed = layer origin (for pixbuf-local placement) + scroll offset.
            let offset_x = layer_bounds.origin.x + soff.0;
            let offset_y = layer_bounds.origin.y + soff.1;
            if has_items {
                render_display_list_range(
                    display_list,
                    &mut layer.pixbuf,
                    start,
                    end.min(display_list.items.len()),
                    child_ranges,
                    offset_x,
                    offset_y,
                    dpi_factor,
                    renderer_resources,
                    font_manager,
                    glyph_cache,
                    render_state,
                    blended,
                )?;
            }
        }

        Ok(())
    }

    /// Composite all layers bottom-up into the final output pixmap.
    /// Clear the root layer to `color` from now on (see the field).
    pub const fn set_clear_color(&mut self, color: [u8; 4]) {
        self.clear_color = color;
    }

    pub fn composite_frame(&self, output: &mut AzulPixmap, dpi_factor: f32) {
        self.composite_frame_counted(output, dpi_factor, &crate::cpu_counters::FrameCounts::new());
    }

    /// [`Self::composite_frame`] counting the pixels its composites wrote into `counts`
    /// ([`Counter::PxBlitted`](crate::cpu_counters::Counter::PxBlitted)): the frame's counters.
    pub fn composite_frame_counted(
        &self,
        output: &mut AzulPixmap,
        dpi_factor: f32,
        counts: &crate::cpu_counters::FrameCounts,
    ) {
        // Start from root layer, with an identity device transform, unclipped.
        self.composite_layer_recursive(
            self.root_layer,
            output,
            MAT3_IDENTITY,
            None,
            dpi_factor,
            counts,
        );
    }

    /// `parent_m` maps the PARENT's local device-pixel space to output
    /// device-pixel space — identity for children of the root (the root blits
    /// at the origin, untransformed, exactly as before).
    ///
    /// A layer's own mapping composes THREE pieces, applied to a layer-local
    /// pixel in this order: the layer's live transform (its translation is in
    /// LOGICAL units, so it is device-scaled here; the linear part is
    /// unit-free), then placement at `bounds.origin`, then the parent chain.
    /// Before this, the recursion carried plain offsets and `layer.transform`
    /// was NEVER READ at composite time — allocation promoted a transformed
    /// layer and stored its live matrix, rendering rasterised its content,
    /// and the final blit put the pixels back at the untransformed layout
    /// position. That silent drop is why a mid-animation frame with a
    /// provably-correct engine state (sampled tx=176, 143, 85, 27 across
    /// ticks) produced byte-identical screenshots: every layer of the
    /// pipeline agreed except the last one.
    ///
    /// Children inherit `this_m`, so a scrollbar or opacity layer INSIDE an
    /// animated subtree travels with it.
    #[allow(clippy::cast_possible_truncation)] // bounded pixel/coord/colour/glyph cast
    fn composite_layer_recursive(
        &self,
        layer_id: LayerId,
        output: &mut AzulPixmap,
        parent_h: Mat3,
        clip: Option<(i32, i32, i32, i32)>,
        dpi_factor: f32,
        counts: &crate::cpu_counters::FrameCounts,
    ) {
        let Some(layer) = self.layers.get(&layer_id) else {
            return;
        };

        // this_h: layer-local device pixels -> output device pixels, as a
        // 3x3 homography over column vectors `[x; y; 1]` so a perspective
        // parent carries its foreshortening into every descendant. Affine
        // layers (all of them outside a 3D transform) keep a trivial third
        // row and take the affine / integer-blit paths below unchanged.
        let this_h = if layer_id == self.root_layer {
            // The root blits at the origin, untransformed — same special case
            // the offset-based recursion had.
            parent_h
        } else {
            let t = &layer.transform;
            let dpi = f64::from(dpi_factor);
            // The layer's live transform with its logical translation scaled
            // to device pixels (linear part is unit-free; the perspective
            // coefficients multiply coordinates, so they scale by 1/dpi)...
            let layer_h: Mat3 = [
                t.sx,
                t.shx,
                t.tx * dpi,
                t.shy,
                t.sy,
                t.ty * dpi,
                f64::from(layer.perspective_row[0]) / dpi,
                f64::from(layer.perspective_row[1]) / dpi,
                f64::from(layer.perspective_row[2]),
            ];
            // ...then placed at bounds.origin - moved by the frames painted in
            // place around it (`Layer::inherited_offset`: the page's scroll) -
            // then through the parent chain (column-vector matrices: the
            // rightmost factor applies first).
            // A layer reaching past the point it turns about (a reference
            // frame's) is turned about that point, its own origin offset from
            // it.
            let pivot = layer.transform_origin.unwrap_or(layer.bounds.origin);
            // A reference frame's layer turns about its box's corner WHERE THE CORNER IS: the
            // flat walk (`GroupGeometry::of`, `o = bounds.origin * dpi`) and WebRender do not
            // round it, and its pixels are resampled either way. Rounded here, a full repaint
            // composited a frame at a fractional device position up to half a pixel from where
            // the damage repaint of the same frame puts it. Every other layer (a scroll frame,
            // an opacity group) is placed on a whole pixel and takes the integer blit.
            let place_at = |logical: f32| {
                if layer.transform_origin.is_some() {
                    f64::from(logical) * dpi
                } else {
                    layout_offset_device_px(logical, dpi)
                }
            };
            let place = mat3_translation(
                place_at(pivot.x - layer.inherited_offset.0),
                place_at(pivot.y - layer.inherited_offset.1),
            );
            let from_pivot = mat3_translation(
                f64::from(layer.bounds.origin.x - pivot.x) * dpi,
                f64::from(layer.bounds.origin.y - pivot.y) * dpi,
            );
            mat3_mul(&parent_h, &mat3_mul(&place, &mat3_mul(&layer_h, &from_pivot)))
        };
        let this_m = mat3_affine_part(&this_h);
        let is_affine = mat3_is_affine(&this_h);

        // The clips WRAPPING this layer, recorded at allocation in the
        // parent's content space: `parent_h` (the rebased chain handed down)
        // is exactly the parent-content -> device mapping, so apply it and
        // join the chain. Only tightened when that mapping is a pure
        // translation — same policy as the scroll-frame window below.
        let clip = match layer.static_clip {
            Some(sc) if layer_id != self.root_layer => {
                let pm = mat3_affine_part(&parent_h);
                let translation_only = mat3_is_affine(&parent_h)
                    && (pm.sx - 1.0).abs() < IDENTITY_EPSILON_F64
                    && pm.shy.abs() < IDENTITY_EPSILON_F64
                    && pm.shx.abs() < IDENTITY_EPSILON_F64
                    && (pm.sy - 1.0).abs() < IDENTITY_EPSILON_F64;
                if translation_only {
                    let dpi = f64::from(dpi_factor);
                    // Already where it is: `render_layers` moved each
                    // wrapping clip by the frames it was opened in.
                    let (sx, sy) = (sc.origin.x, sc.origin.y);
                    // The pixels a paint under the clip may write (`AzRect::pixel_box`: both
                    // edges truncated, A2-cpu-06). Rounded, a layer under a clip that ends
                    // between two pixels lost the column the clip starts in and gained the
                    // one it ends in, against every fill under the same clip.
                    #[allow(clippy::cast_possible_truncation)] // saturating; cut to the frame below
                    let r = (
                        (f64::from(sx) * dpi + pm.tx) as i32,
                        (f64::from(sy) * dpi + pm.ty) as i32,
                        (f64::from(sx + sc.size.width) * dpi + pm.tx) as i32,
                        (f64::from(sy + sc.size.height) * dpi + pm.ty) as i32,
                    );
                    Some(clip.map_or(r, |c| {
                        (c.0.max(r.0), c.1.max(r.1), c.2.min(r.2), c.3.min(r.3))
                    }))
                } else {
                    clip
                }
            }
            _ => clip,
        };

        // Pure-integer-translation fast path — bit-identical to the old
        // offset blit for every untransformed layer (which is all of them,
        // outside an active animation / drag).
        let is_pure_translation = is_affine
            && (this_m.sx - 1.0).abs() < IDENTITY_EPSILON_F64
            && this_m.shy.abs() < IDENTITY_EPSILON_F64
            && this_m.shx.abs() < IDENTITY_EPSILON_F64
            && (this_m.sy - 1.0).abs() < IDENTITY_EPSILON_F64
            && (this_m.tx - this_m.tx.round()).abs() < 1e-6
            && (this_m.ty - this_m.ty.round()).abs() < 1e-6;
        let px_x = this_m.tx.round() as i32;
        let px_y = this_m.ty.round() as i32;

        // An opacity or filter GROUP with layers inside it (a transformed
        // descendant, a scroll frame, an inner group): the effect applies to
        // the group's content AND those layers (CSS Color 4 `opacity`, Filter
        // Effects 1), so they are flattened into a copy of the group's pixels
        // first - each composited in the group's own space - and the result
        // is faded / filtered once. Composited straight onto `output` after
        // the group, they escaped it: flora's unchecked check box (an
        // opacity-0 mark around a rotated, layered tick) showed its tick.
        // A turned layer flattens its layers the same way and is turned once,
        // as the rasterizer turns a reference frame's surface: both resample
        // the same composite, rather than one blending each child through the
        // matrix and the other blending first and turning after.
        let is_group = layer_id != self.root_layer
            && !layer.is_backdrop_filter
            && (layer.opacity < 1.0 || !layer.filters.is_empty() || !is_pure_translation)
            && !layer.children.is_empty();
        if is_group {
            let dpi = f64::from(dpi_factor);
            let mut flattened = layer.pixbuf.clone_pixmap();
            // A child's window-absolute origin, rebased into this layer's
            // content space - `child_base` below without the mapping to the
            // output (that is applied once, to the flattened group).
            let local_base = mat3_translation(
                -(layout_offset_device_px(layer.bounds.origin.x, dpi)
                    + layout_offset_device_px(layer.scroll_offset.0, dpi)),
                -(layout_offset_device_px(layer.bounds.origin.y, dpi)
                    + layout_offset_device_px(layer.scroll_offset.1, dpi)),
            );
            for child_id in &layer.children {
                self.composite_layer_recursive(
                    *child_id,
                    &mut flattened,
                    local_base,
                    None,
                    dpi_factor,
                    counts,
                );
            }
            if !layer.filters.is_empty() {
                apply_layer_filters(&mut flattened, &layer.filters, dpi_factor);
            }
            if is_pure_translation {
                blit_pixmap_clipped(&flattened, output, px_x, px_y, layer.opacity, clip);
            } else if is_affine {
                counts.add(
                    crate::cpu_counters::Counter::PxBlitted,
                    blit_pixmap_affine_clipped(&flattened, output, &this_m, layer.opacity, clip),
                );
            } else {
                blit_pixmap_projective_clipped(&flattened, output, &this_h, layer.opacity, clip);
            }
            return;
        }

        // The root layer IS the frame: copied, not blended over what the frame was cleared to.
        // Blending read and wrote every pixel through `blend_over` for what one copy does,
        // and a clear colour that is neither opaque nor fully transparent (a translucent
        // window) was blended onto itself (A1-40). A root of another size than the output
        // (never, after `resize`) keeps the blit.
        if layer_id == self.root_layer {
            if layer.pixbuf.width == output.width && layer.pixbuf.height == output.height {
                output.data_mut().copy_from_slice(layer.pixbuf.data());
            } else {
                blit_pixmap(&layer.pixbuf, output, 0, 0, 1.0);
            }
        } else if layer.is_backdrop_filter && !layer.filters.is_empty() {
            // `backdrop-filter`: the backdrop (parent + earlier siblings) is
            // ALREADY composited into `output` at this point (bottom-up
            // order). Snapshot the region under the layer's bounds, run the
            // filter on that copy, write it back, THEN blit the layer's own
            // (unfiltered) content on top. Snapshot placement uses the
            // translation of the full mapping, so a backdrop-filter layer
            // inside a moved subtree filters the pixels actually under it.
            let w = layer.pixbuf.width;
            let h = layer.pixbuf.height;
            let snap = snapshot_region(output, px_x, px_y, w, h);
            let mut backdrop = AzulPixmap {
                data: snap.into(),
                width: w,
                height: h,
            };
            apply_layer_filters(&mut backdrop, &layer.filters, dpi_factor);
            write_region(output, &backdrop.data, w, h, px_x, px_y);
            blit_pixmap_clipped(&layer.pixbuf, output, px_x, px_y, layer.opacity, clip);
        } else {
            // Apply filters at composite time (to the layer's own content).
            let src = if layer.filters.is_empty() {
                None
            } else {
                let mut filtered = layer.pixbuf.clone_pixmap();
                apply_layer_filters(&mut filtered, &layer.filters, dpi_factor);
                Some(filtered)
            };

            let src_pixbuf = src.as_ref().unwrap_or(&layer.pixbuf);
            if is_pure_translation
                && layer.seeded_backdrop
                && layer.opacity >= 1.0
                && layer.filters.is_empty()
            {
                copy_pixmap_clipped(src_pixbuf, output, px_x, px_y, clip);
            } else if is_pure_translation {
                blit_pixmap_clipped(src_pixbuf, output, px_x, px_y, layer.opacity, clip);
            } else if is_affine {
                counts.add(
                    crate::cpu_counters::Counter::PxBlitted,
                    blit_pixmap_affine_clipped(src_pixbuf, output, &this_m, layer.opacity, clip),
                );
            } else {
                blit_pixmap_projective_clipped(src_pixbuf, output, &this_h, layer.opacity, clip);
            }
        }

        // Composite children in z-order. A child's `bounds.origin` is
        // WINDOW-absolute (every layer's is), so the mapping handed down
        // REBASE-s it into THIS layer's content space: translate by
        // -(this origin + this scroll offset). The root's origin and offset
        // are zero, so direct children of the root keep the absolute
        // placement they always had — but a layer nested in a NON-root layer
        // used to inherit `this_h` (which already places this layer at its
        // absolute origin) and then add its own absolute origin AGAIN: every
        // ancestor origin was double-counted, and a parent's scroll offset
        // never reached it at all. The TextArea widget was the visible case:
        // its inner scroll frame, nested in the demo's scrollable body,
        // painted its placeholder one body-clip-origin lower and to the
        // right of where layout (and hit-testing) put it.
        let children: Vec<LayerId> = layer.children.clone();
        if children.is_empty() {
            return;
        }
        let dpi = f64::from(dpi_factor);
        // Inverse of `place`, snapped the same way.
        let child_base = mat3_mul(
            &this_h,
            &mat3_translation(
                -(layout_offset_device_px(layer.bounds.origin.x, dpi)
                    + layout_offset_device_px(layer.scroll_offset.0, dpi)),
                -(layout_offset_device_px(layer.bounds.origin.y, dpi)
                    + layout_offset_device_px(layer.scroll_offset.1, dpi)),
            ),
        );
        // A scroll frame WINDOWS its children: pixels outside its device rect
        // belong to whatever surrounds the frame. Tighten only on the
        // pure-translation path — scroll frames are never transformed in
        // practice, and an approximate tightening under a live transform
        // would clip wrongly rather than loosely.
        let child_clip =
            if layer_id != self.root_layer && layer.scroll_id.is_some() && is_pure_translation {
                let r = (
                    px_x,
                    px_y,
                    px_x.saturating_add(layer.pixbuf.width as i32),
                    px_y.saturating_add(layer.pixbuf.height as i32),
                );
                Some(clip.map_or(r, |c| {
                    (c.0.max(r.0), c.1.max(r.1), c.2.min(r.2), c.3.min(r.3))
                }))
            } else {
                clip
            };
        for child_id in &children {
            self.composite_layer_recursive(
                *child_id,
                output,
                child_base,
                child_clip,
                dpi_factor,
                counts,
            );
        }
    }
}

impl Layer {
    fn new(id: LayerId, bounds: LogicalRect, pixel_width: u32, pixel_height: u32) -> Self {
        Self {
            id,
            pixbuf: AzulPixmap::new(pixel_width.max(1), pixel_height.max(1)).unwrap_or_else(|| {
                AzulPixmap {
                    data: vec![0; 4].into(),
                    width: 1,
                    height: 1,
                }
            }),
            bounds,
            damage: Vec::new(),
            children: Vec::new(),
            scroll_offset: (0.0, 0.0),
            static_clip: None,
            opacity: 1.0,
            filters: Vec::new(),
            is_backdrop_filter: false,
            transform: TransAffine::new(),
            perspective_row: [0.0, 0.0, 1.0],
            display_list_range: (0, 0),
            scroll_id: None,
            composite_dirty: true,
            seeded_backdrop: false,
            transform_origin: None,
            inherited_shifts: Vec::new(),
            inherited_offset: (0.0, 0.0),
            wrapping_clips: Vec::new(),
        }
    }
}

// ============================================================================
// Layer helper types and functions
// ============================================================================

/// Which Push/Pop pair to match.
#[derive(Clone, Copy)]
enum MatchKind {
    ScrollFrame,
    Opacity,
    Filter,
    BackdropFilter,
    ReferenceFrame,
}

/// Where the layer allocation walk put a reference frame, recorded at its
/// push so its pop undoes exactly that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FramePlacement {
    /// A layer of its own, composited through the frame's matrix.
    Promoted,
    /// Painted in place, moved by its translation
    /// ([`InPlaceShift::Translation`]).
    Moved,
    /// Painted in place: the identity.
    InPlace,
    /// Painted in place although its matrix turns, scales or skews (the
    /// list paints something over it afterwards, or a rounded clip is open):
    /// the rasteriser paints its content into a surface of its own and
    /// composites that through the matrix. A layer opened inside would be
    /// composited into ITS parent layer, around the frame and without the
    /// matrix - so none is opened inside (see `inside_turned_frame` in
    /// `allocate_layers_from_display_list`).
    Turned,
}

/// A frame open at some point of the layer allocation walk, as
/// [`painted_over_later`] needs it: where the pixels painted inside it land
/// in the space around it.
#[derive(Debug, Clone, Copy)]
enum OpenGroup {
    /// A scroll frame: whatever is inside shows through this window (its
    /// clip bounds, in the space around the frame).
    Frame(LogicalRect),
    /// A reference frame: its live matrix and origin, `None` for the
    /// identity.
    Transform(Option<(azul_core::transform::ComputedTransform3D, LogicalPosition)>),
}

/// "Anywhere": the extent of pixels whose place cannot be told (a
/// perspective matrix).
static UNBOUNDED: LogicalRect = LogicalRect {
    origin: LogicalPosition {
        x: -1.0e30,
        y: -1.0e30,
    },
    size: LogicalSize {
        width: 2.0e30,
        height: 2.0e30,
    },
};

/// Do two rects share any area?
fn rects_overlap(a: &LogicalRect, b: &LogicalRect) -> bool {
    a.origin.x < b.origin.x + b.size.width
        && b.origin.x < a.origin.x + a.size.width
        && a.origin.y < b.origin.y + b.size.height
        && b.origin.y < a.origin.y + a.size.height
}

/// Does the list paint anything over the group that closes at `end`, later
/// in the same layer (before `parent_end`)?
///
/// A layer is composited after ALL of its parent's own items, so such a
/// group must be painted in place, where list order is paint order.
/// `extent` is where the group's pixels can land, in the space of its push;
/// `open_groups` the frames open around that push, outermost first: once
/// the walk leaves one, the extent is seen through it (a scroll frame's
/// window, a reference frame's matrix). An item inside a scroll frame opened
/// later counts as that frame's whole window, and a reference frame opened
/// later as its content moved by its live matrix. Conservative: a false
/// "yes" costs a layer, never a wrong picture.
fn painted_over_later(
    display_list: &DisplayList,
    end: usize,
    parent_end: usize,
    extent: LogicalRect,
    open_groups: &[OpenGroup],
    live_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> bool {
    let items = &display_list.items;
    // Where each later frame ends and what it paints: the list's index, not a walk from the
    // frame's push to its pop for every frame after every candidate group (A1-39).
    let index = display_list.frame_index();
    let mut extent = extent;
    // The frames around the group the walk has not left yet.
    let mut enclosing = open_groups.len();
    // Frames opened after the group and still open: scroll windows (`Some`)
    // and identity reference frames (`None`), innermost last.
    let mut later: Vec<Option<LogicalRect>> = Vec::new();
    let stop = parent_end.min(items.len());
    let mut i = end.saturating_add(1);
    while i < stop {
        let item = &items[i];
        match item {
            DisplayListItem::PushScrollFrame { clip_bounds, .. } => {
                later.push(Some(*clip_bounds.inner()));
            }
            DisplayListItem::PushReferenceFrame {
                transform_key,
                initial_transform,
                bounds,
            } => {
                let m = live_transforms
                    .get(&transform_key.id)
                    .unwrap_or(initial_transform);
                if is_identity_2d(&m.m) {
                    later.push(None);
                } else {
                    // Everything it paints, moved - then past its pop.
                    let frame = index.frame_at(i);
                    let content = index
                        .extent_with(items, i, live_transforms)
                        .unwrap_or_else(|| frame.map_or_else(|| *bounds.inner(), |f| f.extent));
                    let moved = affine_rect_about(m, bounds.inner().origin, content)
                        .unwrap_or(UNBOUNDED);
                    let seen = later.iter().flatten().next().copied().unwrap_or(moved);
                    if rects_overlap(&seen, &extent) {
                        return true;
                    }
                    i = frame
                        .map_or_else(|| find_matching_pop(items, i, MatchKind::ReferenceFrame), |f| f.end)
                        .saturating_add(1);
                    continue;
                }
            }
            DisplayListItem::PopScrollFrame | DisplayListItem::PopReferenceFrame => {
                if later.pop().is_none() && enclosing > 0 {
                    // A frame around the group closes: outside it the group
                    // shows through it.
                    enclosing -= 1;
                    extent = match open_groups[enclosing] {
                        OpenGroup::Frame(window) => window,
                        OpenGroup::Transform(None) => extent,
                        OpenGroup::Transform(Some((m, origin))) => {
                            affine_rect_about(&m, origin, extent).unwrap_or(UNBOUNDED)
                        }
                    };
                }
            }
            DisplayListItem::HitTestArea { .. } => {}
            other if !other.is_state_management() => {
                // (A run's ink as the list knows it, A3-core-26.)
                if let Some(b) = display_list.visual_bounds_of(i).or_else(|| other.bounds()) {
                    // Inside a later scroll frame it shows somewhere in the
                    // outermost one's window.
                    let seen = later.iter().flatten().next().copied().unwrap_or(b);
                    if rects_overlap(&seen, &extent) {
                        return true;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// Find the matching Pop for a given Push at index `start`.
#[allow(clippy::match_same_arms)] // enum/value mapping/dispatch table: one arm per input variant
                                  // (or cross-type bindings that can't merge)
fn find_matching_pop(items: &[DisplayListItem], start: usize, kind: MatchKind) -> usize {
    let mut depth = 1u32;
    for (i, item) in items.iter().enumerate().skip(start + 1) {
        match (item, kind) {
            (DisplayListItem::PushScrollFrame { .. }, MatchKind::ScrollFrame) => depth += 1,
            (DisplayListItem::PopScrollFrame, MatchKind::ScrollFrame) => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            (DisplayListItem::PushOpacity { .. }, MatchKind::Opacity) => depth += 1,
            (DisplayListItem::PopOpacity, MatchKind::Opacity) => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            (DisplayListItem::PushFilter { .. }, MatchKind::Filter) => depth += 1,
            (DisplayListItem::PopFilter, MatchKind::Filter) => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            (DisplayListItem::PushBackdropFilter { .. }, MatchKind::BackdropFilter) => depth += 1,
            (DisplayListItem::PopBackdropFilter, MatchKind::BackdropFilter) => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            (DisplayListItem::PushReferenceFrame { .. }, MatchKind::ReferenceFrame) => depth += 1,
            (DisplayListItem::PopReferenceFrame, MatchKind::ReferenceFrame) => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    items.len()
}

/// Scroll a frame's clip region by *moving the pixels already on screen* and
/// return the newly-exposed strip(s) (logical coords) that still need painting.
///
/// This is the thin-strip optimisation for scrolling: instead of repainting the
/// whole `clip_bounds` viewport every frame, we `memmove` the pixels that are
/// still visible and only re-rasterise the strip that scrolled into view. For a
/// 30px scroll of a 200×100 viewport that turns ~20k painted px into ~6k.
///
/// Sign convention is the renderer's, NOT the legacy `compute_exposed_rects`:
/// `render_single_item`/`scroll_rect` draw a content item at `position - offset`,
/// so a *positive* `delta` (the user scrolled further down/right) moves on-screen
/// content UP/LEFT. We therefore move the existing pixels UP/LEFT and expose a
/// strip at the trailing (bottom/right) edge. (`compute_exposed_rects` and
/// `CompositorState::scroll_layer`, which assumed the inverse and were called by nothing but
/// their tests, are removed: A1-41.)
///
/// Only pixels strictly inside the (clamped) clip rectangle are moved, so the
/// scrollbar, the parent background and sibling content outside the frame are
/// left untouched. Diagonal scroll (both axes in one frame — mobile pan) is
/// handled as TWO strips: the vertical move + horizontal move are separable 1-D
/// passes, so the net effect is a 2-D translation and the exposed region is an
/// L-shape (a full-width top/bottom strip + a full-height left/right strip).
/// The two strips overlap in one corner; that corner is simply repainted twice,
/// which is correct (the caller clears then renders each item once).
///
/// Returns an empty vec when nothing moved, or `[clip_bounds]` when the shift is
/// large enough that the whole viewport is exposed (caller repaints in full).
///
/// NOTE: the move copies *composited* pixels, so a scroll frame whose content is
/// not opaque over its clip can drag whatever showed through. Real scroll
/// containers paint an opaque background or fully cover their box, so this is a
/// known, documented limitation rather than a correctness bug for the common case.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
pub fn scroll_shift_region(
    pixmap: &mut AzulPixmap,
    clip_bounds: &LogicalRect,
    delta: (f32, f32),
    new_offset: (f32, f32),
    dpi_factor: f32,
) -> Vec<LogicalRect> {
    scroll_shift_region_impl(
        pixmap,
        clip_bounds,
        delta,
        new_offset,
        dpi_factor,
        false,
        &mut None,
    )
}

/// Pixels a frame moved inside its target instead of painting them again (a scroll, a pan of
/// a view), as a presenter that can move the pixels it already shows needs them.
///
/// Device pixels of the frame, y down. For every pixel `p` of `dst`, `new[p] = old[p - (dx,
/// dy)]`: `dst` is the moved clip cut to where its source lies in the clip too,
/// `clip ∩ (clip + (dx, dy))`. The rest of the clip (the strip that came into view) and
/// whatever is painted over the moved content is in the frame's paint damage, which is
/// presented AFTER the moves and wins over them. The invariant: the previous frame, with the
/// frame's moves applied in order (as `memmove`), then the paint damage copied from the new
/// frame, is the new frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentMove {
    /// The destination: `(x, y, width, height)`.
    pub dst: (u32, u32, u32, u32),
    /// Device pixels the content moved to the right (negative: to the left). A scroll delta
    /// `px_dx` moves the content by `-px_dx`.
    pub dx: i32,
    /// Device pixels the content moved down (negative: up).
    pub dy: i32,
}

/// [`scroll_shift_region`], and the move it made (`None` when nothing was moved: a delta of no
/// device pixel, an empty clip, or a move larger than the clip, whose strips are the clip).
pub fn scroll_shift_region_moved(
    pixmap: &mut AzulPixmap,
    clip_bounds: &LogicalRect,
    delta: (f32, f32),
    new_offset: (f32, f32),
    dpi_factor: f32,
) -> (Vec<LogicalRect>, Option<PresentMove>) {
    let mut moved = None;
    let strips = scroll_shift_region_impl(
        pixmap,
        clip_bounds,
        delta,
        new_offset,
        dpi_factor,
        false,
        &mut moved,
    );
    (strips, moved)
}

/// [`scroll_shift_region`] with EXACT strips (no 1-px over-cover). The
/// over-cover guards fractional-dpi seams, but for the round-3 patch blit
/// (gated on INTEGRAL physical deltas) it reaches INTO the blit
/// destination — clearing and re-blending one column of carried LCD text,
/// which can never byte-match an unclipped render (the colorimetric blend
/// reads neighbours). Exact strips cover exactly the vacated pixels.
pub fn scroll_shift_region_exact(
    pixmap: &mut AzulPixmap,
    clip_bounds: &LogicalRect,
    delta: (f32, f32),
    new_offset: (f32, f32),
    dpi_factor: f32,
) -> Vec<LogicalRect> {
    scroll_shift_region_impl(
        pixmap,
        clip_bounds,
        delta,
        new_offset,
        dpi_factor,
        true,
        &mut None,
    )
}

#[allow(clippy::too_many_lines)]
fn scroll_shift_region_impl(
    pixmap: &mut AzulPixmap,
    clip_bounds: &LogicalRect,
    delta: (f32, f32),
    new_offset: (f32, f32),
    dpi_factor: f32,
    exact_strips: bool,
    // Set to the move that was made, for the frame's present information.
    moved: &mut Option<PresentMove>,
) -> Vec<LogicalRect> {
    // The "just move the pixels" cost of a scroll frame, made visible as a
    // phase: this memmove inside OUR pixmap (plus the strip raster the
    // caller does after) IS the scroll fast path on the CPU backend - there
    // is no OS-compositor layer move below it.
    let _p = crate::probe::Probe::span("scroll_shift_memmove");
    // Physical shift = difference of the ROUNDED offsets, not the rounded
    // difference. Rounding each frame's delta independently accumulates up to
    // 0.5px of error per step at fractional dpi (the moved block drifts away
    // from the freshly-rasterised strips, showing internal seams); anchoring
    // both ends to the absolute offset keeps the cumulative error ≤ 1px
    // forever: round(new·dpi) − round(prev·dpi) telescopes across frames.
    //
    // An offset is whatever the app scrolled to: `as i32` saturates a hostile one (1e30) at the
    // ends of the range, and the difference of two of those, like the `abs` below, overflows
    // (a dev build panicked in `abs` of `i32::MIN`). They saturate too: a shift that large is
    // larger than any clip, whichever way it overflowed.
    let prev_offset = (new_offset.0 - delta.0, new_offset.1 - delta.1);
    let px_dx = ((new_offset.0 * dpi_factor).round() as i32)
        .saturating_sub((prev_offset.0 * dpi_factor).round() as i32);
    let px_dy = ((new_offset.1 * dpi_factor).round() as i32)
        .saturating_sub((prev_offset.1 * dpi_factor).round() as i32);

    // Nothing actually moved (sub-pixel jitter rounds to zero).
    if px_dx == 0 && px_dy == 0 {
        return Vec::new();
    }

    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;

    // Clip rectangle in physical pixels, clamped to the pixmap: the pixels a paint under the
    // clip may write, by the fills' rule (`AzRect::pixel_box`: `as i32` on both edges - the one
    // clip rule of the CPU path, A2-cpu-06). The far edges used to be `ceil`: for a clip that
    // ends at 1600.5 the fills stop at column 1599 and the move took column 1600, the
    // neighbour's, along. (The near edges are clamped at 0, where `as i32` and `floor` agree.)
    let cx0 = ((clip_bounds.origin.x * dpi_factor).floor() as i32).clamp(0, pw);
    let cy0 = ((clip_bounds.origin.y * dpi_factor).floor() as i32).clamp(0, ph);
    let cx1 = (((clip_bounds.origin.x + clip_bounds.size.width) * dpi_factor) as i32).clamp(0, pw);
    let cy1 = (((clip_bounds.origin.y + clip_bounds.size.height) * dpi_factor) as i32).clamp(0, ph);
    let region_w = cx1 - cx0;
    let region_h = cy1 - cy0;
    if region_w <= 0 || region_h <= 0 {
        return Vec::new();
    }

    // Shift exceeds the region — every pixel is exposed, so skip the memmove and
    // let the caller repaint the whole clip.
    if px_dx.unsigned_abs() >= region_w.unsigned_abs()
        || px_dy.unsigned_abs() >= region_h.unsigned_abs()
    {
        return vec![*clip_bounds];
    }

    // Dispatch to a specialised mover. The common single-axis cases get a tight
    // 1-D pass; diagonal pan gets a SINGLE-pass 2-D move (each row copied once
    // from its diagonally-offset source) instead of two sequential full passes —
    // half the memory traffic. (no-op is already handled by the early return.)
    // The movers shift content up / left for a positive delta: the content moved by its
    // negative, (dx, dy) = (-px_dx, -px_dy). The destination is the region cut to where its
    // source is in the region: [cx0, cx1) moved by dx and cut to [cx0, cx1), the same in y.
    // (The shift is smaller than the region: checked above. The region is inside the pixmap.)
    #[allow(clippy::cast_sign_loss)]
    {
        let (dx, dy) = (-px_dx, -px_dy);
        let (x0, x1) = (cx0.max(cx0 + dx), cx1.min(cx1 + dx));
        let (y0, y1) = (cy0.max(cy0 + dy), cy1.min(cy1 + dy));
        *moved = Some(PresentMove {
            dst: (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32),
            dx,
            dy,
        });
    }
    let stride_px = pw;
    let data = pixmap.data_mut();
    match (px_dx != 0, px_dy != 0) {
        (false, true) => shift_vertical_1d(data, stride_px, cx0, cy0, cx1, cy1, px_dy),
        (true, false) => shift_horizontal_1d(data, stride_px, cx0, cy0, cx1, cy1, px_dx),
        (true, true) => shift_diagonal_2d(data, stride_px, cx0, cy0, cx1, cy1, px_dx, px_dy),
        (false, false) => {}
    }

    // Exposed strip(s) in LOGICAL coords. Over-cover the moving edge by one
    // physical pixel so dpi rounding never leaves a 1px white seam between the
    // moved block and the freshly-painted strip. One strip per moved axis, so
    // diagonal pan yields two (an L-shape, overlapping in one corner).
    //
    // Strips are derived from the CLAMPED region (`cx0..cx1`/`cy0..cy1`, the
    // pixels the memmove actually touched), not the raw `clip_bounds`. When
    // the clip extends past the pixmap (container taller than the window),
    // the raw clip's trailing edge is off-screen — a strip placed there
    // clamps to nothing, nothing repaints, and the rows at the WINDOW edge
    // keep their pre-shift content: a stale duplicated band that gets
    // re-dragged on every subsequent scroll.
    let cbx = cx0 as f32 / dpi_factor;
    let cby = cy0 as f32 / dpi_factor;
    let cbw = (cx1 - cx0) as f32 / dpi_factor;
    let cbh = (cy1 - cy0) as f32 / dpi_factor;
    let mut exposed = Vec::new();
    if px_dy != 0 {
        let over = if exact_strips { 0.0 } else { 1.0 };
        let h_logical = (px_dy.abs() as f32 + over) / dpi_factor;
        let h = h_logical.min(cbh);
        let y = if px_dy > 0 {
            // bottom strip exposed
            cby + cbh - h
        } else {
            // top strip exposed
            cby
        };
        exposed.push(LogicalRect {
            origin: LogicalPosition { x: cbx, y },
            size: LogicalSize {
                width: cbw,
                height: h,
            },
        });
    }
    if px_dx != 0 {
        let over = if exact_strips { 0.0 } else { 1.0 };
        let w_logical = (px_dx.abs() as f32 + over) / dpi_factor;
        let w = w_logical.min(cbw);
        let x = if px_dx > 0 {
            // right strip exposed
            cbx + cbw - w
        } else {
            // left strip exposed
            cbx
        };
        exposed.push(LogicalRect {
            origin: LogicalPosition { x, y: cby },
            size: LogicalSize {
                width: w,
                height: cbh,
            },
        });
    }
    exposed
}

// --- scroll_shift_region movers -------------------------------------------
// All three operate in PHYSICAL pixels on the raw RGBA buffer. `cx0..cx1` /
// `cy0..cy1` is the clamped clip region; `stride_px` is the buffer width in
// pixels. They only ever touch bytes inside the clip rectangle. Sign of the
// `px_*` deltas follows the renderer: positive = content moves up/left, so the
// exposed strip is the trailing (bottom/right) edge.

/// Single-axis VERTICAL move: shift whole rows up (`px_dy>0`) or down (`px_dy`<0).
/// Iteration order is chosen so a row read as a source is never already
/// overwritten (src and dst row SETS overlap, so order matters).
#[inline]
#[allow(clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
fn shift_vertical_1d(
    data: &mut [u8],
    stride_px: i32,
    cx0: i32,
    cy0: i32,
    cx1: i32,
    cy1: i32,
    px_dy: i32,
) {
    let col_bytes = ((cx1 - cx0) * 4) as usize;
    let row_off = |row: i32| ((row * stride_px + cx0) as usize) * 4;
    if px_dy > 0 {
        // Content up: dst = src - px_dy (dst < src) → iterate top→bottom.
        for dst in cy0..(cy1 - px_dy) {
            let s = row_off(dst + px_dy);
            data.copy_within(s..s + col_bytes, row_off(dst));
        }
    } else {
        let amt = -px_dy;
        // Content down: dst = src + amt (dst > src) → iterate bottom→top.
        for dst in ((cy0 + amt)..cy1).rev() {
            let s = row_off(dst - amt);
            data.copy_within(s..s + col_bytes, row_off(dst));
        }
    }
}

/// Single-axis HORIZONTAL move: shift each row's pixels left (`px_dx>0`) or right
/// (`px_dx`<0). Source and dest overlap WITHIN a row, so `copy_within`'s memmove
/// semantics handle it directly — no per-row ordering needed.
#[inline]
#[allow(clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
fn shift_horizontal_1d(
    data: &mut [u8],
    stride_px: i32,
    cx0: i32,
    cy0: i32,
    cx1: i32,
    cy1: i32,
    px_dx: i32,
) {
    let col_bytes = ((cx1 - cx0) * 4) as usize;
    let row_off = |row: i32| ((row * stride_px + cx0) as usize) * 4;
    if px_dx > 0 {
        let shift = (px_dx * 4) as usize;
        for row in cy0..cy1 {
            let left = row_off(row);
            data.copy_within(left + shift..left + col_bytes, left);
        }
    } else {
        let shift = ((-px_dx) * 4) as usize;
        for row in cy0..cy1 {
            let left = row_off(row);
            data.copy_within(left..left + col_bytes - shift, left + shift);
        }
    }
}

/// Diagonal (two-axis) pan in ONE pass: each destination row is copied directly
/// from its diagonally-offset source row, applying the column shift in the same
/// `copy_within`. Because |`px_dy`| ≥ 1, the source and dest rows are always
/// DIFFERENT rows ≥ one stride apart, so the per-copy byte ranges never overlap
/// regardless of the horizontal direction — only the row iteration order (by
/// `px_dy` sign) matters, exactly as in the vertical case. This does the work of
/// the two 1-D passes with half the memory traffic.
#[inline]
#[allow(clippy::cast_sign_loss)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
fn shift_diagonal_2d(
    data: &mut [u8],
    stride_px: i32,
    cx0: i32,
    cy0: i32,
    cx1: i32,
    cy1: i32,
    px_dx: i32,
    px_dy: i32,
) {
    let span_cols = (cx1 - cx0) - px_dx.abs();
    if span_cols <= 0 {
        return; // horizontal shift covers the whole region — nothing to keep
    }
    let len = (span_cols * 4) as usize;
    // Column starts for the kept span: content-left reads from the right, etc.
    let (src_col, dst_col) = if px_dx > 0 {
        (cx0 + px_dx, cx0)
    } else {
        (cx0, cx0 - px_dx)
    };
    let src_byte = |row: i32| ((row * stride_px + src_col) as usize) * 4;
    let dst_byte = |row: i32| ((row * stride_px + dst_col) as usize) * 4;
    if px_dy > 0 {
        // Content up: src row = dst + px_dy (below) → iterate top→bottom.
        for dst in cy0..(cy1 - px_dy) {
            let s = src_byte(dst + px_dy);
            data.copy_within(s..s + len, dst_byte(dst));
        }
    } else {
        let amt = -px_dy;
        // Content down: src row = dst - amt (above) → iterate bottom→top.
        for dst in ((cy0 + amt)..cy1).rev() {
            let s = src_byte(dst - amt);
            data.copy_within(s..s + len, dst_byte(dst));
        }
    }
}

/// The scroll frames, reference frames and clips open at one point of a
/// display-list walk, and how they move what is painted there: an item
/// inside frames scrolled by a total of [`Self::scrolled`] is painted that
/// far up and left of its display-list bounds (`pos - offset`, the rule the
/// raster paints with), then through the reference frames around it
/// ([`Self::on_screen`]), and only inside [`Self::visible`].
///
/// THE walk the scroll-damage producers share ([`collect_scroll_shifts`],
/// [`scroll_fast_path_eligible_in`], [`overlay_rects_after_frame_in`]), so
/// "where is this item on screen" has one answer among them.
struct ScrollStack<'a> {
    offsets: &'a ScrollOffsetMap,
    /// The live matrices of the reference frames; a frame missing here is
    /// painted with the matrix baked into its push.
    transforms: Option<&'a HashMap<usize, azul_core::transform::ComputedTransform3D>>,
    /// The frames open here: id, offset, and clip on screen.
    open: Vec<(LocalScrollId, (f32, f32), LogicalRect)>,
    /// The `PushClip`s open here, on screen.
    clips: Vec<LogicalRect>,
    scrolled: (f32, f32),
    /// The reference frames open here, each about its origin on screen.
    frames: FrameStack,
}

impl<'a> ScrollStack<'a> {
    const fn new(offsets: &'a ScrollOffsetMap) -> Self {
        Self {
            offsets,
            transforms: None,
            open: Vec::new(),
            clips: Vec::new(),
            scrolled: (0.0, 0.0),
            frames: FrameStack { frames: Vec::new() },
        }
    }

    /// A walk that reads each reference frame's live matrix from `transforms`.
    const fn with_transforms(
        offsets: &'a ScrollOffsetMap,
        transforms: &'a HashMap<usize, azul_core::transform::ComputedTransform3D>,
    ) -> Self {
        let mut stack = Self::new(offsets);
        stack.transforms = Some(transforms);
        stack
    }

    /// Where `r`, in the display-list space of what is painted here, is
    /// painted on screen; `None` through a matrix with perspective.
    fn on_screen(&self, r: LogicalRect) -> Option<LogicalRect> {
        self.frames.map(moved_by(r, self.scrolled))
    }

    /// How far what is painted here is moved up and left on screen when it
    /// is only moved: the scroll offsets less the reference frames'
    /// translations, the offset the rasteriser paints it with. `None` inside
    /// a frame that turns, scales or tilts what it paints.
    fn placement(&self) -> Option<(f32, f32)> {
        let (tx, ty) = self.frames.translation()?;
        Some((self.scrolled.0 - tx, self.scrolled.1 - ty))
    }

    /// How far the frames open here move what is painted here. Read it
    /// BEFORE stepping over an item: a `PushScrollFrame`'s clip is in the
    /// space around the frame it opens.
    const fn scrolled(&self) -> (f32, f32) {
        self.scrolled
    }

    /// The part of the screen what is painted here can show in: every open
    /// frame's and clip's rect on screen, intersected. `None` when nothing
    /// is open.
    fn visible(&self) -> Option<LogicalRect> {
        self.open
            .iter()
            .map(|(_, _, clip)| *clip)
            .chain(self.clips.iter().copied())
            .reduce(intersect_logical_rects)
    }

    /// Is a push of `scroll_id` open here?
    fn is_open(&self, scroll_id: LocalScrollId) -> bool {
        self.open.iter().any(|(id, ..)| *id == scroll_id)
    }

    /// Walk over `item`: a push opens its frame or clip, a pop closes the
    /// innermost one.
    fn step(&mut self, item: &DisplayListItem) {
        match item {
            DisplayListItem::PushScrollFrame {
                scroll_id,
                clip_bounds,
                ..
            } => {
                let offset = self
                    .offsets
                    .get(scroll_id)
                    .copied()
                    .unwrap_or((0.0, 0.0));
                let on_screen = self.on_screen(*clip_bounds.inner()).unwrap_or(UNBOUNDED);
                self.open.push((*scroll_id, offset, on_screen));
                self.scrolled.0 += offset.0;
                self.scrolled.1 += offset.1;
            }
            DisplayListItem::PopScrollFrame => {
                if let Some((_, offset, _)) = self.open.pop() {
                    self.scrolled.0 -= offset.0;
                    self.scrolled.1 -= offset.1;
                }
            }
            DisplayListItem::PushClip { bounds, .. } => {
                self.clips
                    .push(self.on_screen(*bounds.inner()).unwrap_or(UNBOUNDED));
            }
            DisplayListItem::PopClip => {
                self.clips.pop();
            }
            DisplayListItem::PushReferenceFrame {
                transform_key,
                initial_transform,
                bounds,
            } => {
                let m = self
                    .transforms
                    .and_then(|live| live.get(&transform_key.id))
                    .copied()
                    .unwrap_or(*initial_transform);
                self.frames
                    .push(moved_by(*bounds.inner(), self.scrolled).origin, m);
            }
            DisplayListItem::PopReferenceFrame => {
                self.frames.pop();
            }
            _ => {}
        }
    }
}

/// Do two rects agree to a hundredth of a pixel?
fn same_rect(a: &LogicalRect, b: &LogicalRect) -> bool {
    (a.origin.x - b.origin.x).abs() < 0.01
        && (a.origin.y - b.origin.y).abs() < 0.01
        && (a.size.width - b.size.width).abs() < 0.01
        && (a.size.height - b.size.height).abs() < 0.01
}

/// `r` as painted inside frames that moved it by `by`.
const fn moved_by(r: LogicalRect, by: (f32, f32)) -> LogicalRect {
    LogicalRect {
        origin: LogicalPosition {
            x: r.origin.x - by.0,
            y: r.origin.y - by.1,
        },
        size: r.size,
    }
}

/// Every push of `scroll_id` with the index of its matching pop, in list
/// order. More than one for a SPLIT frame: the display list closes a frame
/// around a box painted outside it (a fixed header, an escaping absolute
/// box) and reopens it after (`DisplayListGenerator::enter_scroll_chain`).
fn frame_pushes(display_list: &DisplayList, scroll_id: LocalScrollId) -> Vec<(usize, usize)> {
    let items = &display_list.items;
    let index = display_list.frame_index();
    let mut found: Vec<(usize, usize)> = Vec::new();
    // The scroll frames open at the item: the place in `found` of the ones asked for.
    let mut open: Vec<Option<usize>> = Vec::new();
    for &i in index.stage() {
        match &items[i] {
            DisplayListItem::PushScrollFrame { scroll_id: sid, .. } => {
                let asked_for = (*sid == scroll_id).then(|| {
                    // (Never popped: to the end of the list.)
                    found.push((i, items.len()));
                    found.len() - 1
                });
                open.push(asked_for);
            }
            DisplayListItem::PopScrollFrame => {
                if let Some(Some(at)) = open.pop() {
                    found[at].1 = i;
                }
            }
            _ => {}
        }
    }
    found
}

/// Decide whether scroll frame `scroll_id` may use the [`scroll_shift_region`]
/// memmove fast path, or whether the caller must full-repaint the clip instead.
///
/// [`scroll_fast_path_eligible_in`] with no other frame's offset known: every
/// frame around `scroll_id` counts as unscrolled, so a frame nested in a
/// scrolled one (a clip the caller projected) is refused.
#[must_use]
pub fn scroll_fast_path_eligible(
    display_list: &DisplayList,
    scroll_id: LocalScrollId,
    clip_bounds: &LogicalRect,
    scroll_offset: (f32, f32),
    prev_offset: (f32, f32),
) -> bool {
    scroll_fast_path_eligible_in(
        display_list,
        scroll_id,
        clip_bounds,
        scroll_offset,
        prev_offset,
        &ScrollOffsetMap::new(),
        &HashMap::new(),
    )
}

/// Decide whether scroll frame `scroll_id` may use the [`scroll_shift_region`]
/// memmove fast path, or whether the caller must full-repaint the clip instead.
///
/// The memmove drags whatever is composited inside the clip. That is only WRONG
/// when transparent gaps in the SCROLLING content let static "backdrop" pixels
/// (painted *behind* the frame) show through and get dragged along. Per the
/// project's aggressive policy: take the fast path UNLESS that exact condition is
/// proven — i.e. fall back ONLY when (a) something is painted behind the frame
/// within the clip AND (b) the scrolling content does not opaquely cover the clip.
///
/// `clip_bounds` is the frame's clip ON SCREEN, where the memmove runs - what
/// [`collect_scroll_shifts`] hands over. `scroll_offset` is the frame's
/// current offset and `prev_offset` the offset the pixels being moved were
/// rendered at; `scroll_offsets` are the current offsets of every frame (the
/// map the clip was projected with), `transforms` the live matrices of the
/// reference frames. Every item the check reads is moved onto the screen by
/// the frames open around it (`ScrollStack`), so a
/// scroll box keeps the fast path on a SCROLLED page: it used to give up on
/// every frame nested in a scrolled one, and each scroll step of a box on a
/// page taller than its window repainted the whole box. Coverage must hold at
/// BOTH offsets, since the memmove drags pixels composited at the OLD one. A
/// SPLIT frame's content is every push of it. A scroll frame over
/// nothing-but-the-clear-color is always eligible (no backdrop to drag). A
/// frame inside a reference frame that turns or scales it is not: its content
/// does not move along the screen's axes. Returns `true` when there is no
/// such frame (nothing to do).
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
#[allow(clippy::match_same_arms)]
// enum/value mapping/dispatch table: one arm per input variant (or cross-type bindings that can't
// merge)
#[must_use]
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
pub fn scroll_fast_path_eligible_in(
    display_list: &DisplayList,
    scroll_id: LocalScrollId,
    clip_bounds: &LogicalRect,
    scroll_offset: (f32, f32),
    prev_offset: (f32, f32),
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> bool {
    scroll_fast_path_eligible_with(
        display_list,
        &frame_pushes(display_list, scroll_id),
        scroll_id,
        clip_bounds,
        scroll_offset,
        prev_offset,
        scroll_offsets,
        transforms,
    )
}

/// [`scroll_fast_path_eligible_in`] with the frame's pushes ([`frame_pushes`]) found by the
/// caller: a scroll step asks this and then for the overlays, and each found them again - two
/// more passes over the list, each with a walk from the push to its pop.
#[allow(clippy::too_many_arguments, clippy::implicit_hasher)]
fn scroll_fast_path_eligible_with(
    display_list: &DisplayList,
    pushes: &[(usize, usize)],
    scroll_id: LocalScrollId,
    clip_bounds: &LogicalRect,
    scroll_offset: (f32, f32),
    prev_offset: (f32, f32),
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> bool {
    let _p = crate::probe::Probe::span("scroll_fastpath_check");

    let items = &display_list.items;
    let Some(&(start, _)) = pushes.first() else {
        return true; // no frame for this id → nothing to shift
    };

    // The backdrop - what is painted before the frame - each item with the
    // offset of the frames open around it. One turned over the clip cannot be
    // told from a flat fill: the clip is repainted.
    // (Of the items that are only moved the fills count, `backdrop_drags_invisibly`: they and
    // the pushes and pops are the stage of the list. Of the turned ones every item does.)
    let index = display_list.frame_index();
    let stage = index.stage();
    let mut stack = ScrollStack::with_transforms(scroll_offsets, transforms);
    let mut backdrop: Vec<(&DisplayListItem, (f32, f32))> = Vec::new();
    let mut seen = 0usize;
    for at in stage.iter().copied().take_while(|&i| i < start).chain([start]) {
        if let Some(place) = stack.placement() {
            if at < start {
                backdrop.push((&items[at], place));
            }
        } else {
            // (A run's ink as the list knows it, A3-core-26: a turned run's wide last glyph
            // over the clip is a turned item over the clip.)
            let over_the_clip = (seen..(at + 1).min(start)).any(|i| {
                let turned = display_list.visual_bounds_of(i).map(|b| stack.on_screen(b));
                turned.is_some_and(|b| b.is_none_or(|b| rects_overlap(&b, clip_bounds)))
            });
            if over_the_clip {
                return false;
            }
        }
        if at < start {
            stack.step(&items[at]);
        }
        seen = at + 1;
    }
    // The frames AROUND this one, and the part of the frame's clip they let
    // show - what `collect_scroll_shifts` hands over. A clip placed anywhere
    // else was placed by offsets this map does not hold (a caller that passes
    // none, for a frame nested in a scrolled one), and nothing read below
    // would be on screen: the conservative full-clip repaint.
    let Some(around) = stack.placement() else {
        return false;
    };
    let own_clip = match &items[start] {
        DisplayListItem::PushScrollFrame {
            clip_bounds: own, ..
        } => moved_by(*own.inner(), around),
        _ => return false,
    };
    let visible = stack
        .visible()
        .map_or(own_clip, |outer| intersect_logical_rects(own_clip, outer));
    if !same_rect(&visible, clip_bounds) {
        return false;
    }

    // The frame's CONTENT, every push of it, each item with what the frames
    // nested INSIDE this one add: the item is painted at
    // `bounds - around - offset - inner` for this frame's `offset`.
    let own_in_map = scroll_offsets
        .get(&scroll_id)
        .copied()
        .unwrap_or((0.0, 0.0));
    // A turned item inside it covers no part of the clip for certain. Only the opaque fills
    // are kept (the one thing read from the content below), and the walk ends with the
    // frame's last pop.
    //
    // Each fill is kept as the part of it that SHOWS, on screen at this map's offsets: cut by
    // the clips and scroll frames opened INSIDE this frame (those move with the content; the
    // frame's own clip and the ones around it do not, and are not applied here). A fill
    // inside a nested clip used to count with its full bounds: a 400 px ground inside a
    // 100 px clip "covered" a 300 px frame, and the move dragged the backdrop that shows
    // around the clip (A1-48).
    let mut content: Vec<LogicalRect> = Vec::new();
    let mut stack = ScrollStack::with_transforms(scroll_offsets, transforms);
    let last_pop = pushes.iter().map(|&(_, e)| e).max().unwrap_or(0);
    // How many frames and clips were open just inside this frame's push.
    let mut inside_from = (0usize, 0usize);
    for i in stage.iter().copied().take_while(|&i| i <= last_pop) {
        let it = &items[i];
        if pushes.iter().any(|&(s, e)| i > s && i < e) {
            if let (Some(r), Some(at)) = (opaque_fill_rect(it), stack.placement()) {
                let shown = stack.open[inside_from.0.min(stack.open.len())..]
                    .iter()
                    .map(|(_, _, clip)| *clip)
                    .chain(stack.clips[inside_from.1.min(stack.clips.len())..].iter().copied())
                    .fold(moved_by(r, at), intersect_logical_rects);
                if shown.size.width > 0.0 && shown.size.height > 0.0 {
                    content.push(shown);
                }
            }
        }
        stack.step(it);
        if pushes.iter().any(|&(s, _)| s == i) {
            inside_from = (stack.open.len(), stack.clips.len());
        }
    }

    // NOTE on overlays: anything painted AFTER the frame that overlaps the
    // clip (the frame's own scrollbar, an open dropdown, a tooltip, a fixed
    // header between the halves of a split frame) gets dragged by the
    // memmove. That does NOT make the frame ineligible — the caller repaints
    // those regions after the shift via [`overlay_rects_after_frame_in`] (a
    // scrollbar would otherwise disable the fast path for every scroll
    // container).

    // (a) Best case: the SCROLLING content opaquely covers the clip (projected
    // onto the screen — at BOTH the old offset, where the dragged pixels were
    // rendered, and the new one). Then nothing behind can ever show through,
    // so the shift is always safe.
    // The fills where they are painted at the new offset. At the previous one each was
    // `scroll_offset - prev_offset` further right and down, so they covered the clip then if
    // these cover the clip moved that far left and up: one list for both questions.
    // (`content` is on screen at the map's offset for this frame, `own_in_map`; at
    // `scroll_offset` every fill is `scroll_offset - own_in_map` further up and left.)
    let fills: Vec<LogicalRect> = content
        .iter()
        .map(|&shown| moved_by(shown, (scroll_offset.0 - own_in_map.0, scroll_offset.1 - own_in_map.1)))
        .collect();
    let since = (scroll_offset.0 - prev_offset.0, scroll_offset.1 - prev_offset.1);
    if rect_covered_by(clip_bounds, &fills) && rect_covered_by(&moved_by(*clip_bounds, since), &fills) {
        return true;
    }

    backdrop_drags_invisibly(&backdrop, clip_bounds)
}

/// Whether what is painted BEHIND a moved region (`backdrop`: each item with
/// the offset of the frames around it) drags invisibly when the region's
/// pixels are moved inside `clip_bounds` - the second chance of a scroll
/// move ([`scroll_fast_path_eligible_in`]) and of a view's move
/// ([`execute_virtual_view_shift`]) whose content has gaps.
fn backdrop_drags_invisibly(
    backdrop: &[(&DisplayListItem, (f32, f32))],
    clip_bounds: &LogicalRect,
) -> bool {
    // (b) Content has gaps. The drag is only VISIBLE if a NON-UNIFORM backdrop
    // shows through. Scan items behind the frame for SIGNIFICANT backdrop fills
    // (≥10% of the clip) — borders, text, shadows, thin/small decorations smear
    // imperceptibly and are ignored (aggressive policy: fall back only on a
    // proven artifact). Classify each significant backdrop item:
    //   - flat opaque Rect  → track its colour
    //   - Image / gradient  → non-uniform → not safe
    // Then: no significant backdrop → safe (only the clear behind); a single flat
    // colour that COVERS the clip → drags invisibly → safe; mixed colours, a
    // partial cover, or any non-uniform fill → full-repaint.
    let clip_area = (clip_bounds.size.width * clip_bounds.size.height).max(1.0);
    let mut backdrop_fills: Vec<LogicalRect> = Vec::new();
    let mut backdrop_color: Option<ColorU> = None;
    // From the TOP down: once flat fills of one colour cover the clip,
    // nothing painted under them shows (a scroll box's own background over
    // the page's: two colours in the list, one on screen).
    for &(it, at) in backdrop.iter().rev() {
        if it.is_state_management() {
            continue;
        }
        let b = match it.bounds() {
            Some(b) => moved_by(b, at),
            None => continue,
        };
        if !rects_overlap_or_adjacent(&b, clip_bounds, 0.0) {
            continue;
        }
        // Area of this item within the clip; ignore negligible coverage.
        let ix = b.origin.x.max(clip_bounds.origin.x);
        let iy = b.origin.y.max(clip_bounds.origin.y);
        let ix1 = (b.origin.x + b.size.width).min(clip_bounds.origin.x + clip_bounds.size.width);
        let iy1 = (b.origin.y + b.size.height).min(clip_bounds.origin.y + clip_bounds.size.height);
        let isect_area = ((ix1 - ix).max(0.0)) * ((iy1 - iy).max(0.0));
        if isect_area < clip_area * 0.10 {
            continue; // negligible — thin border / small decoration
        }
        match it {
            DisplayListItem::Rect {
                color,
                border_radius,
                ..
            } if color.a == 255 && border_radius.is_zero() => {
                match backdrop_color {
                    None => backdrop_color = Some(*color),
                    Some(prev) if prev == *color => {}
                    Some(_) => return false, // ≥2 distinct backdrop colours → visible
                }
                backdrop_fills.push(b);
                if rect_covered_by(clip_bounds, &backdrop_fills) {
                    return true; // what is under this cover never shows
                }
            }
            DisplayListItem::Rect { .. } => {} // translucent / rounded — let it drag
            DisplayListItem::Image { .. }
            | DisplayListItem::LinearGradient { .. }
            | DisplayListItem::RadialGradient { .. }
            | DisplayListItem::ConicGradient { .. } => return false, // non-uniform fill
            _ => {}                            // border/text/shadow/scrollbar etc. — negligible
        }
    }
    if backdrop_fills.is_empty() {
        return true; // only the clear (or negligible decoration) behind
    }
    // Single flat colour: safe only if it fills the whole clip (else its edge
    // against the clear would drag visibly).
    rect_covered_by(clip_bounds, &backdrop_fills)
}

/// `r` mapped by the affine part of `m` ABOUT `origin` - the convention the
/// compositor renders a reference frame with (the matrix acts in the frame's
/// local space, whose origin is the frame's bounds origin). `None` for a
/// non-affine matrix (perspective), whose image of a rect is not a rect.
fn affine_rect_about(
    m: &azul_core::transform::ComputedTransform3D,
    origin: LogicalPosition,
    r: LogicalRect,
) -> Option<LogicalRect> {
    let mm = &m.m;
    let affine = mm[0][2] == 0.0
        && mm[0][3] == 0.0
        && mm[1][2] == 0.0
        && mm[1][3] == 0.0
        && (mm[3][3] - 1.0).abs() < f32::EPSILON;
    if !affine {
        return None;
    }
    let (mut min_x, mut min_y) = (f32::MAX, f32::MAX);
    let (mut max_x, mut max_y) = (f32::MIN, f32::MIN);
    for (cx, cy) in [
        (r.origin.x, r.origin.y),
        (r.origin.x + r.size.width, r.origin.y),
        (r.origin.x, r.origin.y + r.size.height),
        (r.origin.x + r.size.width, r.origin.y + r.size.height),
    ] {
        let (px, py) = (cx - origin.x, cy - origin.y);
        let x = px * mm[0][0] + py * mm[1][0] + mm[3][0] + origin.x;
        let y = px * mm[0][1] + py * mm[1][1] + mm[3][1] + origin.y;
        min_x = min_x.min(x);
        min_y = min_y.min(y);
        max_x = max_x.max(x);
        max_y = max_y.max(y);
    }
    Some(LogicalRect::new(
        LogicalPosition::new(min_x, min_y),
        LogicalSize::new(max_x - min_x, max_y - min_y),
    ))
}

/// Result of diffing the GPU-animated values between two frames.
#[derive(Debug, Default)]
pub struct GpuValueDamage {
    /// Regions to repaint (scrollbar bounds whose thumb/opacity value changed).
    pub rects: Vec<LogicalRect>,
    /// A changed transform is bound to a `PushReferenceFrame` (drag / CSS
    /// transform animation): the moved CONTENT's extent isn't derivable from
    /// the item alone, so the caller must full-repaint.
    pub needs_full: bool,
    /// How many items the scans that found this damage read (a whole list each): what the frame
    /// counts as `Counter::ScanItems`. Nothing is read when no key a list binds changed.
    pub scanned_items: u64,
}

/// Diff the GPU value maps of two frames and damage the items BOUND to the
/// changed keys.
///
/// Scrollbar thumb position, scrollbar fade opacity, and drag/CSS transforms
/// live in the GPU value cache; display-list items only carry the KEYS, so
/// they compare `is_visually_equal` while the pixels must change. Without
/// this channel, the `ScrollBarStyled` equality arm would freeze the thumb
/// (missed damage); with it, an idle window reaches `FrameDamage::None` even
/// with scrollbars present.
///
/// The rects are in VIEWPORT space, where the backends consume damage: each
/// is moved by the current `scroll_offsets` of the scroll frames around its
/// item - the offsets the frame is rendered with - the same projection the
/// display-list diff (`compute_display_list_damage`) and
/// `collect_scroll_shifts` apply. An item inside a scrolled frame is painted
/// that far above its display-list bounds; damaged at those bounds, the band
/// that changed stayed stale - a scroll box's thumb on a scrolled PAGE (whose
/// frame is the viewport's) did not follow its box, and an animated node on
/// it left trails. A frame that scrolled this frame as well repaints its own
/// content through its scroll shift; these rects land where the change is
/// now.
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
#[must_use]
pub fn gpu_value_damage(
    display_list: &DisplayList,
    old_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    old_opacities: &HashMap<usize, f32>,
    new_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    new_opacities: &HashMap<usize, f32>,
    scroll_offsets: &ScrollOffsetMap,
) -> GpuValueDamage {
    gpu_value_damage_of(
        display_list,
        &changed_keys(old_transforms, new_transforms),
        &changed_keys(old_opacities, new_opacities),
        old_transforms,
        new_transforms,
        old_opacities,
        new_opacities,
        scroll_offsets,
    )
}

/// Whether a scrollbar at opacity `was` and at opacity `is` (`None`: no value, painted at 1) paint
/// other pixels. Each colour of the bar is drawn at its alpha scaled by the opacity and rounded
/// to a whole 8-bit alpha, and a bar below 0.001 is not drawn: a fade that moves the opacity by
/// less than a step of the alpha is a frame of the same picture.
fn bar_paints_another_alpha(
    info: &crate::solver3::display_list::ScrollbarDrawInfo,
    was: Option<f32>,
    is: Option<f32>,
) -> bool {
    let (was, is) = (was.unwrap_or(1.0), is.unwrap_or(1.0));
    if (was > 0.001) != (is > 0.001) {
        return true;
    }
    if was <= 0.001 {
        return false;
    }
    let alpha = |color: ColorU, opacity: f32| (f32::from(color.a) * opacity.clamp(0.0, 1.0)).round() as u8;
    [info.track_color, info.button_color, info.thumb_color]
        .into_iter()
        .any(|color| alpha(color, was) != alpha(color, is))
}

/// The keys whose value differs between two frames: changed, new or gone.
fn changed_keys<V: PartialEq>(
    old: &HashMap<usize, V>,
    new: &HashMap<usize, V>,
) -> std::collections::HashSet<usize> {
    let mut changed = std::collections::HashSet::new();
    for (k, v) in new {
        if old.get(k) != Some(v) {
            changed.insert(*k);
        }
    }
    // A key can only be gone if the old map holds one the new one does not: with every new
    // key found in the old map and the same count, there is none.
    if old.len() != new.len() || !changed.is_empty() {
        for k in old.keys() {
            if !new.contains_key(k) {
                changed.insert(*k);
            }
        }
    }
    changed
}

/// The keys of a window whose value differs between two frames ([`changed_keys`] of each
/// kind), found ONCE per frame: every list of the window (its own and every view's) is asked
/// what it owes for them, and each used to find them again from the full maps.
#[derive(Debug, Default)]
struct ChangedValues {
    transforms: std::collections::HashSet<usize>,
    opacities: std::collections::HashSet<usize>,
    colors: std::collections::HashSet<usize>,
}

impl ChangedValues {
    fn between(old: &WindowGpuValues, new: &WindowGpuValues) -> Self {
        Self {
            transforms: changed_keys(&old.transforms, &new.transforms),
            opacities: changed_keys(&old.opacities, &new.opacities),
            colors: changed_keys(&old.colors, &new.colors),
        }
    }

    fn is_empty(&self) -> bool {
        self.transforms.is_empty() && self.opacities.is_empty() && self.colors.is_empty()
    }
}

/// [`gpu_value_damage`] for keys already known to have changed (`changed_t`, `changed_o`).
fn gpu_value_damage_of(
    display_list: &DisplayList,
    changed_t: &std::collections::HashSet<usize>,
    changed_o: &std::collections::HashSet<usize>,
    old_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    new_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    old_opacities: &HashMap<usize, f32>,
    new_opacities: &HashMap<usize, f32>,
    scroll_offsets: &ScrollOffsetMap,
) -> GpuValueDamage {
    let mut out = GpuValueDamage::default();
    if changed_t.is_empty() && changed_o.is_empty() {
        return out;
    }
    // A key that changed and that this list does not bind (another DOM's frame, a stale key)
    // changes none of its pixels: no walk of the list (the keys it binds were found once, with
    // its index).
    let index = display_list.frame_index();
    if !index.binds_a_transform_key(changed_t) && !index.binds_an_opacity_key(changed_o) {
        return out;
    }
    out.scanned_items += display_list.items.len() as u64;

    // A moved reference frame damages its CONTENT at both the old and the
    // new position: `reference_frame_extent`, transformed by each matrix
    // ABOUT THE FRAME ORIGIN (`affine_rect_about`) — the same convention the
    // compositor renders with. Only a non-affine matrix (perspective) is
    // genuinely unknowable and keeps the full-repaint fallback; the previous
    // blanket needs_full made EVERY spring/move tick a full-frame repaint.
    let items = &display_list.items;
    // THE walk of the scroll frames open at each item (`ScrollStack`, shared
    // with the scroll-shift producers): an item is painted `scrolled` up and
    // left of its display-list bounds.
    let mut stack = ScrollStack::new(scroll_offsets);
    // The reference frames AROUND the item, as the previous frame painted
    // them and as this one does: a toast card sliding inside the toast
    // column (`translateX(-50%)`) is painted through the column's matrix
    // too, and its damage left half the card unrepainted without it.
    let mut frames_old = FrameStack::default();
    let mut frames_new = FrameStack::default();
    let both = |out: &mut GpuValueDamage, r: LogicalRect, old_frames: &FrameStack, new_frames: &FrameStack| {
        match (old_frames.map(r), new_frames.map(r)) {
            (Some(a), Some(b)) => {
                out.rects.push(a);
                if a != b {
                    out.rects.push(b);
                }
            }
            _ => out.needs_full = true,
        }
    };
    for (idx, item) in items.iter().enumerate() {
        let scrolled = stack.scrolled();
        stack.step(item);
        match item {
            DisplayListItem::PushReferenceFrame {
                transform_key,
                bounds,
                initial_transform,
            } => {
                let origin = moved_by(*bounds.inner(), scrolled).origin;
                let old_m = old_transforms
                    .get(&transform_key.id)
                    .copied()
                    .unwrap_or(*initial_transform);
                let new_m = new_transforms
                    .get(&transform_key.id)
                    .copied()
                    .unwrap_or(*initial_transform);
                // A key that is new in the values (the frame is new in the list, or the value is
                // the matrix the list was built with) paints the frame as it was painted: nothing
                // moved. A frame that is in the new list only is the item diff's.
                if changed_t.contains(&transform_key.id) && old_m != new_m {
                    // What the frame paints WITH the frames inside it moved by their
                    // matrices, as each frame painted them (A2-cpu-04): `None` is an inner
                    // perspective, unbounded.
                    // As POINTS (`FrameIndex::hull_with`), not as the box around them: they go
                    // through this frame's matrix and the frames around it next, and a box
                    // around a turned box, turned again, is not the turned box turned again
                    // (a spinner's arc: 66 px of damage for 32 px).
                    let content_with = |values: &HashMap<usize, azul_core::transform::ComputedTransform3D>| {
                        index.hull_with(items, idx, values, COMPOSITE_REACH).map(|mut hull| {
                            for point in &mut hull {
                                point.0 -= scrolled.0;
                                point.1 -= scrolled.1;
                            }
                            hull
                        })
                    };
                    let (content_old, content_new) = (content_with(old_transforms), content_with(new_transforms));
                    // With the matrix each frame PAINTED it with: a key without a
                    // value is painted with the list's own matrix (`raster.rs`, the
                    // `PushReferenceFrame` arm), not with the identity.
                    // The content through its own matrix and the frames
                    // around it, in one go (`FrameStack::map_hull`).
                    let through = |frames: &FrameStack,
                                   m: &azul_core::transform::ComputedTransform3D,
                                   content: Option<Vec<crate::solver3::display_list::HullPoint>>| {
                        let mut frames = frames.clone();
                        frames.push(origin, *m);
                        content.and_then(|content| frames.map_hull(&content))
                    };
                    match (
                        through(&frames_old, &old_m, content_old),
                        through(&frames_new, &new_m, content_new),
                    ) {
                        (Some(a), Some(b)) => {
                            out.rects.push(a);
                            out.rects.push(b);
                        }
                        _ => out.needs_full = true,
                    }
                }
                frames_old.push(origin, old_m);
                frames_new.push(origin, new_m);
            }
            DisplayListItem::PopReferenceFrame => {
                frames_old.pop();
                frames_new.pop();
            }
            DisplayListItem::ScrollBarStyled { info } => {
                let thumb_moved = info
                    .thumb_transform_key
                    .is_some_and(|k| changed_t.contains(&k.id));
                let faded = info.opacity_key.is_some_and(|k| {
                    changed_o.contains(&k.id)
                        && bar_paints_another_alpha(
                            info,
                            old_opacities.get(&k.id).copied(),
                            new_opacities.get(&k.id).copied(),
                        )
                });
                if faded {
                    // Every colour of the bar fades: the whole bar, which covers the thumb's
                    // old AND new position.
                    both(&mut out, moved_by(info.bounds.0, scrolled), &frames_old, &frames_new);
                } else if thumb_moved {
                    // The thumb alone moved: the track and the buttons are the pixels they
                    // were. What the two thumbs do not share is repainted (the bar is drawn
                    // under it there), with the corner arcs and the fringe of the edge.
                    let painted = |transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>| {
                        let matrix = info
                            .thumb_transform_key
                            .and_then(|key| transforms.get(&key.id))
                            .copied()
                            .unwrap_or(info.thumb_initial_transform);
                        let t = *info.thumb_bounds.inner();
                        LogicalRect {
                            origin: LogicalPosition {
                                x: t.origin.x + matrix.m[3][0],
                                y: t.origin.y + matrix.m[3][1],
                            },
                            size: t.size,
                        }
                    };
                    let (was, is) = (painted(old_transforms), painted(new_transforms));
                    let reach = radii_of(&info.thumb_border_radius)
                        .iter()
                        .fold(0.0f32, |most, r| most.max(r.0).max(r.1))
                        + 2.0;
                    let mut pieces = rect_minus(was, is);
                    pieces.extend(rect_minus(is, was));
                    for piece in pieces {
                        let piece = grown_thumb_piece(piece, was, is, reach);
                        both(&mut out, moved_by(piece, scrolled), &frames_old, &frames_new);
                    }
                }
            }
            DisplayListItem::PushOpacity {
                bounds,
                opacity_key: Some(k),
                ..
            } => {
                // A faded group repaints inside its own bounds — precise,
                // unlike a moved reference frame whose content extent is
                // unknowable from the item.
                if changed_o.contains(&k.id) {
                    // All of what the group paints fades (A2-gpu-06), not only its box: where
                    // the frames inside it were painted and where they are (A1-60).
                    for values in [old_transforms, new_transforms] {
                        // As points where the group holds frames (`opacity_hull_with`): the
                        // box around them is taken once, after the frames around the group.
                        if let Some(mut hull) = index.opacity_hull_with(items, idx, values, COMPOSITE_REACH) {
                            for point in &mut hull {
                                point.0 -= scrolled.0;
                                point.1 -= scrolled.1;
                            }
                            match (frames_old.map_hull(&hull), frames_new.map_hull(&hull)) {
                                (Some(a), Some(b)) => {
                                    out.rects.push(a);
                                    if a != b {
                                        out.rects.push(b);
                                    }
                                }
                                _ => out.needs_full = true,
                            }
                            continue;
                        }
                        let faded = index
                            .opacity_extent_with(items, idx, values)
                            .unwrap_or_else(|| *bounds.inner());
                        both(&mut out, moved_by(faded, scrolled), &frames_old, &frames_new);
                    }
                }
            }
            _ => {}
        }
    }
    // A changed key bound to nothing in THIS display list (another DOM's
    // scrollbar, a stale key) is ignored — it cannot affect these pixels.
    out
}

/// The bound background colours that changed between two frames
/// (`extract_gpu_colors` of each), damaged where each bound rect is painted:
/// its bounds moved by the scroll frames around it and mapped through every
/// reference frame it is inside, about each frame's origin, with the
/// frame's live matrix (`transforms`, else the matrix the list was built
/// with). A colour fade frame repaints its rect and nothing else. A
/// perspective matrix around a changed rect asks for a full repaint.
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
#[must_use]
pub fn color_value_damage(
    display_list: &DisplayList,
    old_colors: &HashMap<usize, ColorU>,
    new_colors: &HashMap<usize, ColorU>,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    scroll_offsets: &ScrollOffsetMap,
) -> GpuValueDamage {
    color_value_damage_of(
        display_list,
        &changed_keys(old_colors, new_colors),
        transforms,
        scroll_offsets,
    )
}

/// [`color_value_damage`] for colour keys already known to have changed.
fn color_value_damage_of(
    display_list: &DisplayList,
    changed_colors: &std::collections::HashSet<usize>,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    scroll_offsets: &ScrollOffsetMap,
) -> GpuValueDamage {
    let changed = |key: usize| changed_colors.contains(&key);
    let mut out = GpuValueDamage::default();
    if changed_colors.is_empty() {
        return out;
    }
    // Only a colour bound to a background of THIS list changes its pixels.
    let index = display_list.frame_index();
    if !changed_colors.iter().any(|k| index.binds_a_color_key(*k)) {
        return out;
    }
    out.scanned_items += display_list.items.len() as u64;
    let mut stack = ScrollStack::new(scroll_offsets);
    // The reference frames open at the current item, each with the matrix
    // it is painted with now.
    let mut frames = FrameStack::default();
    for (idx, item) in display_list.items.iter().enumerate() {
        let scrolled = stack.scrolled();
        stack.step(item);
        match item {
            DisplayListItem::PushReferenceFrame {
                transform_key,
                initial_transform,
                bounds,
            } => {
                let m = transforms
                    .get(&transform_key.id)
                    .copied()
                    .unwrap_or(*initial_transform);
                frames.push(moved_by(*bounds.inner(), scrolled).origin, m);
            }
            DisplayListItem::PopReferenceFrame => {
                frames.pop();
            }
            DisplayListItem::Rect { bounds, .. } => {
                let Some(key) = display_list.color_binding(idx) else {
                    continue;
                };
                if !changed(key.id) {
                    continue;
                }
                match frames.map(moved_by(*bounds.inner(), scrolled)) {
                    Some(r) => out.rects.push(r),
                    None => out.needs_full = true,
                }
            }
            _ => {}
        }
    }
    out
}

/// How deep the views of a window nest (a view whose child holds views of its own) before the
/// value damage stops following them and asks for a full repaint.
const MAX_VIEW_DEPTH: usize = 8;

/// What a frame owes for the GPU values that changed since the frame before, in the window's
/// list AND in the lists of the `VirtualView`s it shows: [`gpu_value_damage`] and
/// [`color_value_damage`] of each list, the views' rects moved to where the view paints
/// its content.
///
/// A node inside a view that carries a CSS `transform`, `opacity` or a fading background
/// binds its key in the view's own list; the parent's list holds one `VirtualView` item that
/// stays byte-identical while the value moves, so the parent's diff finds nothing and the
/// frame - the picture of a map zoomed by a write of the transform alone - was skipped as idle
/// (and painted with the matrix the list was built with when it was not).
///
/// A view's list is 0-relative and the rasteriser paints it at the item's `bounds.origin +
/// content_offset` in the space of the list around it (`raster.rs`, the `VirtualView` arm),
/// clipped to the item's box: a rect found in the child lands there, is cut to the box, and
/// goes on through the scroll frames and reference frames around the item (`ScrollStack`).
/// A child's change that cannot be placed (a matrix with perspective) damages the view's whole
/// box; one around the view damages everything.
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
#[must_use]
pub fn window_value_damage(
    display_list: &DisplayList,
    views: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    old: &WindowGpuValues,
    new: &WindowGpuValues,
    scroll_offsets: &ScrollOffsetMap,
) -> GpuValueDamage {
    // The keys that changed, found once for every list of the window (and nothing to do
    // without one: what `old == new` asked before).
    let changed = ChangedValues::between(old, new);
    if changed.is_empty() {
        return GpuValueDamage::default();
    }
    list_value_damage(display_list, views, old, new, &changed, scroll_offsets, 0)
}

/// [`window_value_damage`] of one list, its rects in the space the list is painted in.
fn list_value_damage(
    list: &DisplayList,
    views: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    old: &WindowGpuValues,
    new: &WindowGpuValues,
    changed: &ChangedValues,
    scroll_offsets: &ScrollOffsetMap,
    depth: usize,
) -> GpuValueDamage {
    let mut out = gpu_value_damage_of(
        list,
        &changed.transforms,
        &changed.opacities,
        &old.transforms,
        &new.transforms,
        &old.opacities,
        &new.opacities,
        scroll_offsets,
    );
    let colors = color_value_damage_of(list, &changed.colors, &new.transforms, scroll_offsets);
    out.rects.extend(colors.rects);
    out.needs_full |= colors.needs_full;
    out.scanned_items += colors.scanned_items;
    if views.is_empty() {
        return out;
    }
    // What the list of each view owes, found before the walk that places it (the views are found
    // once for the list, with its index): a frame whose views owe nothing never walks this list.
    let index = list.frame_index();
    let mut inners: Vec<(usize, Option<GpuValueDamage>)> = Vec::new();
    for &at in index.views() {
        if let DisplayListItem::VirtualView { child_dom_id, .. } = &list.items[at] {
            if let Some(child) = views.get(child_dom_id) {
                let inner = (depth < MAX_VIEW_DEPTH)
                    .then(|| list_value_damage(child, views, old, new, changed, scroll_offsets, depth + 1));
                if let Some(inner) = &inner {
                    out.scanned_items += inner.scanned_items;
                }
                inners.push((at, inner));
            }
        }
    }
    let owes_nothing = |inner: &Option<GpuValueDamage>| {
        inner.as_ref().is_some_and(|d| d.rects.is_empty() && !d.needs_full)
    };
    if inners.iter().all(|(_, inner)| owes_nothing(inner)) {
        return out;
    }
    out.scanned_items += list.items.len() as u64;
    // The frames around each view item, with the live matrices of this frame: a view
    // inside a turned or scaled frame is painted through it.
    let mut stack = ScrollStack::with_transforms(scroll_offsets, &new.transforms);
    // Up to the list's last view: nothing after it is placed here.
    let walked = index.views().last().map_or(0, |last| last + 1);
    for (idx, item) in list.items.iter().enumerate().take(walked) {
        if let DisplayListItem::VirtualView {
            bounds,
            content_offset,
            ..
        } = item
        {
            if let Some((_, inner)) = inners.iter().find(|(at, _)| *at == idx) {
                match inner {
                    None => out.needs_full = true,
                    Some(inner) => {
                        let view_box = *bounds.inner();
                        let (dx, dy) = (
                            view_box.origin.x + content_offset.x,
                            view_box.origin.y + content_offset.y,
                        );
                        for r in &inner.rects {
                            let in_list = LogicalRect {
                                origin: LogicalPosition {
                                    x: r.origin.x + dx,
                                    y: r.origin.y + dy,
                                },
                                size: r.size,
                            };
                            // Outside the box it is behind the view's clip: not this view's pixels.
                            let shown = intersect_logical_rects(in_list, view_box);
                            if shown.size.width <= 0.0 || shown.size.height <= 0.0 {
                                continue;
                            }
                            match stack.on_screen(shown) {
                                Some(on_screen) => out.rects.push(on_screen),
                                None => out.needs_full = true,
                            }
                        }
                        if inner.needs_full {
                            match stack.on_screen(view_box) {
                                Some(on_screen) => out.rects.push(on_screen),
                                None => out.needs_full = true,
                            }
                        }
                    }
                }
            }
        }
        stack.step(item);
    }
    out
}

/// Can the user see any of what `nodes`' animations change, right now?
///
/// A node's GROUP is the reference frame the display list opens for it (or,
/// without one, its opacity group): the item its animation drives. The group
/// is on screen when its content, where the rasteriser PAINTS it, meets
/// `viewport` and every clip around it, and no enclosing opacity group is
/// fully transparent.
///
/// "Where it is painted" is the walk the damage producers share
/// ([`ScrollStack`] with the live matrices): the content less the scroll
/// frames around it, through its own live matrix and every enclosing
/// frame's, each about its box's corner where that corner is painted, in
/// list order. (It used to map through all the frames about their UNSCROLLED
/// corners and subtract the whole scroll afterwards, which is the same thing
/// only while no scroll frame lies inside a frame that turns or scales: a
/// group down a scrolled list inside a scaled panel was placed `(M - 1) x
/// offset` from where it shows, and could be judged off screen while it was
/// in view.) The clips and scroll boxes around the group are taken where
/// they are painted, too, each through the frames it was pushed under.
///
/// The node's OWN opacity is not consulted: it is what its animation drives,
/// and a fade-in that starts at 0 must not cull itself. A perspective matrix
/// on the way out makes the answer "visible" (and a clip under one counts as
/// everywhere): the culler may keep a hidden animation running, never stop a
/// visible one.
///
/// One entry per queried node that has a group in this list. A node missing
/// from the map has none - its keys are not minted yet, or it paints nothing
/// of its own - and the caller decides (the animation culler keeps it).
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
#[must_use]
pub fn node_groups_on_screen(
    display_list: &DisplayList,
    scroll_offsets: &ScrollOffsetMap,
    live_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    live_opacities: &HashMap<usize, f32>,
    viewport: LogicalRect,
    nodes: &std::collections::BTreeSet<azul_core::dom::NodeId>,
) -> std::collections::BTreeMap<azul_core::dom::NodeId, bool> {
    let mut out = std::collections::BTreeMap::new();
    if nodes.is_empty() {
        return out;
    }
    let items = &display_list.items;
    // The frames, scroll boxes and clips open at the current item, as they are painted.
    let mut stack = ScrollStack::with_transforms(scroll_offsets, live_transforms);
    // One entry per open opacity group: is it fully transparent?
    let mut transparent: Vec<bool> = Vec::new();

    for (idx, item) in items.iter().enumerate() {
        let group_node = match item {
            DisplayListItem::PushReferenceFrame { .. } | DisplayListItem::PushOpacity { .. } => {
                node_of(display_list, idx).filter(|n| nodes.contains(n) && !out.contains_key(n))
            }
            _ => None,
        };
        if let Some(node) = group_node {
            // Read BEFORE stepping over the group's own push: the scroll frames around it.
            let scrolled = stack.scrolled();
            // Where the group's content is painted; `None`: it cannot be placed (perspective).
            let on_screen = match item {
                DisplayListItem::PushReferenceFrame {
                    transform_key,
                    initial_transform,
                    bounds,
                } => {
                    let m = live_transforms
                        .get(&transform_key.id)
                        .copied()
                        .unwrap_or(*initial_transform);
                    let content = display_list
                        .frame_index()
                        .extent_with(&display_list.items, idx, live_transforms)
                        .or_else(|| reference_frame_extent(display_list, idx))
                        .unwrap_or_else(|| *bounds.inner());
                    // Through its own matrix and the frames around it, in one go.
                    let mut frames = stack.frames.clone();
                    frames.push(moved_by(*bounds.inner(), scrolled).origin, m);
                    frames.map(moved_by(content, scrolled))
                }
                DisplayListItem::PushOpacity { bounds, .. } => stack.on_screen(*bounds.inner()),
                _ => None,
            };
            let visible = match on_screen {
                None => true,
                Some(r) => {
                    let area = stack
                        .visible()
                        .map_or(viewport, |around| intersect_logical_rects(viewport, around));
                    let shown = intersect_logical_rects(r, area);
                    !transparent.iter().any(|t| *t)
                        && shown.size.width > 0.0
                        && shown.size.height > 0.0
                }
            };
            out.insert(node, visible);
            if out.len() == nodes.len() {
                break;
            }
        }

        stack.step(item);
        match item {
            DisplayListItem::PushOpacity {
                opacity,
                opacity_key,
                ..
            } => {
                let effective = opacity_key
                    .and_then(|k| live_opacities.get(&k.id).copied())
                    .unwrap_or(*opacity);
                transparent.push(effective <= 0.0);
            }
            DisplayListItem::PopOpacity => {
                transparent.pop();
            }
            _ => {}
        }
    }
    out
}

/// Does painting this FRAME of `display_list` need the layered compositor: does a group that
/// only the compositor paints right ([`full_repaint_needs_layers`]) show on the screen?
///
/// A group that is scrolled away, lies past a clip or outside the window counts for nothing:
/// the walk paints none of it, so what it would paint wrong is seen by nobody. One frosted box
/// far down a page made every caret blink, letter and pointer move on that page a repaint of
/// the whole window through layers.
///
/// A group shows while its box does or anything it paints: a shadow, or content that is taller
/// than the box. The two ways paint what lies outside the box differently (the layer is as large
/// as the box, `allocate_layers_from_display_list`), so with the box alone a card's shadow would
/// vanish in the frame its first pixel comes in. Each is looked for a pixel larger on each side,
/// because a frame may paint its scrolled content up to half a device pixel off
/// `scroll_offsets`; what stands under a perspective matrix cannot be placed and counts as shown.
#[allow(clippy::implicit_hasher)] // the map types of the renderer
#[must_use]
pub fn frame_needs_layers(
    display_list: &DisplayList,
    scroll_offsets: &ScrollOffsetMap,
    live_transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    window: LogicalSize,
) -> bool {
    if !super::raster::full_repaint_needs_layers(display_list) {
        return false;
    }
    let larger = |r: LogicalRect, by: f32| {
        LogicalRect::new(
            LogicalPosition::new(r.origin.x - by, r.origin.y - by),
            LogicalSize::new(r.size.width + 2.0 * by, r.size.height + 2.0 * by),
        )
    };
    let screen = larger(LogicalRect::new(LogicalPosition::zero(), window), 1.0);
    let mut stack = ScrollStack::with_transforms(scroll_offsets, live_transforms);
    // The filter groups open at the item: whether each is one of those looked for. And how far
    // the text shadows met inside those paint past their text.
    let mut groups: Vec<bool> = Vec::new();
    let mut halo = 0.0_f32;
    for (index, item) in display_list.items.iter().enumerate() {
        let group = super::raster::layered_group_box(item);
        let painted = if group.is_none() && groups.contains(&true) {
            display_list.visual_bounds_of(index)
        } else {
            group
        };
        if let Some(painted) = painted {
            let Some(painted) = stack.on_screen(painted) else {
                return true;
            };
            let around = stack
                .visible()
                .map_or(screen, |clip| intersect_logical_rects(screen, larger(clip, 1.0)));
            let shown = intersect_logical_rects(larger(painted, 1.0 + halo), around);
            if shown.size.width > 0.0 && shown.size.height > 0.0 {
                return true;
            }
        }
        match item {
            DisplayListItem::PushFilter { .. } | DisplayListItem::PushBackdropFilter { .. } => {
                groups.push(group.is_some());
            }
            DisplayListItem::PopFilter | DisplayListItem::PopBackdropFilter => {
                groups.pop();
                if !groups.contains(&true) {
                    halo = 0.0;
                }
            }
            DisplayListItem::PushTextShadow { shadow } if groups.contains(&true) => {
                halo = halo.max(crate::solver3::display_list::text_shadow_reach(shadow));
            }
            _ => {}
        }
        stack.step(item);
    }
    false
}

/// The offset a scroll frame is painted at: `offset` rounded to a whole device pixel.
///
/// A scroll step moves the pixels of a frame by whole device pixels (`scroll_shift_region`: the
/// difference of the rounded offsets). What a frame paints afterwards, a strip the move exposed
/// or a damage rect, has to be painted at the offset those pixels are at. A frame holds its
/// offset when a step is under half a pixel, and painted at the fractional offset of the scroll
/// manager it stood a fraction of a pixel off the picture a fresh paint gives. Hinted text hid
/// that, because its baseline is a whole pixel. Text without hinting, the default on macOS, puts
/// its baseline in a quarter of a pixel and showed it.
///
/// A dpi that is not a positive number leaves the offset as it is.
#[must_use]
pub fn snap_scroll_offset(offset: (f32, f32), dpi_factor: f32) -> (f32, f32) {
    if !(dpi_factor.is_finite() && dpi_factor > 0.0) {
        return offset;
    }
    let snap = |v: f32| (v * dpi_factor).round() / dpi_factor;
    (snap(offset.0), snap(offset.1))
}

/// [`snap_scroll_offset`] for every frame of a map: the offsets the CPU renderer paints a
/// frame's scroll frames at, in one place for the window's frame, a screenshot and the exits
/// that still fade.
#[must_use]
#[allow(clippy::implicit_hasher)] // the map type of the renderer
pub fn snap_scroll_offsets(offsets: &ScrollOffsetMap, dpi_factor: f32) -> ScrollOffsetMap {
    offsets
        .iter()
        .map(|(id, offset)| (*id, snap_scroll_offset(*offset, dpi_factor)))
        .collect()
}

/// Which scroll frames moved since the previous frame, with their clips
/// PROJECTED INTO VIEWPORT SPACE — the one shared collector for the shell
/// and the e2e twin (they used to carry identical copies).
///
/// `PushScrollFrame.clip_bounds` is the frame's clip in its PARENT's content
/// space (`get_paint_rect` applies no scroll). Damage rects are consumed in
/// viewport space, so a frame NESTED inside a scrolled ancestor — the
/// `TextInput`'s value `<p>` inside a scrolled page column — had its fallback
/// "repaint the whole clip" rect land `outer offset` pixels away from the
/// field: the field kept its old horizontal offset while a correctly placed
/// caret strip beside it rendered at the new one (the seam, 2026-08-31).
/// The walk (`ScrollStack`) keeps an offset stack of the enclosing frames'
/// CURRENT offsets and subtracts it, so top-level frames are unchanged and
/// nested ones land where they are on screen - and cuts each clip to the
/// enclosing frames' and clips' on-screen rects, the part the frame can show
/// in (a box half scrolled out of its container moves only its visible
/// half). A frame inside a moved reference frame is where `transforms`, the
/// live matrices, move it. Returns `(scroll_id, clip, delta, offset)`.
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
#[must_use]
pub fn collect_scroll_shifts(
    display_list: &DisplayList,
    scroll_offsets: &ScrollOffsetMap,
    previous_scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    dpi_factor: f32,
) -> Vec<(LocalScrollId, LogicalRect, (f32, f32), (f32, f32))> {
    let moved = |id: &LocalScrollId, offset: &(f32, f32)| -> Option<(f32, f32)> {
        let prev = previous_scroll_offsets
            .get(id)
            .copied()
            .unwrap_or((0.0, 0.0));
        let delta = (offset.0 - prev.0, offset.1 - prev.1);
        // Threshold in PHYSICAL pixels: a delta that moves the content by at
        // least half a device pixel must repaint (at dpi=2 a 0.3-logical
        // wheel step is already a visible 0.6-device-px move).
        ((delta.0 * dpi_factor).abs() > 0.5 || (delta.1 * dpi_factor).abs() > 0.5).then_some(delta)
    };
    let mut out: Vec<(LocalScrollId, LogicalRect, (f32, f32), (f32, f32))> = Vec::new();
    // A frame is shifted only if its own offset moved: with no offset moved (every frame
    // that is not a scroll step) there is nothing to find in the list.
    if !scroll_offsets.iter().any(|(id, offset)| moved(id, offset).is_some()) {
        return out;
    }
    // The offsets this frame PAINTS at: a frame that shifts paints at its new offset, one
    // whose delta is under half a device pixel keeps the offset it was last painted at
    // (`render_frame`'s `next_scroll_baseline`, the same rule). The clip of a shifting frame
    // inside such a frame is where THOSE offsets put it: placed with the real offsets it
    // was up to half a device pixel off, and the pixel move took a row or column of the
    // neighbour with it or left one of its own behind (A1-45).
    let painted_at: ScrollOffsetMap = scroll_offsets
        .iter()
        .map(|(id, offset)| {
            let at = if moved(id, offset).is_some() {
                *offset
            } else {
                previous_scroll_offsets.get(id).copied().unwrap_or(*offset)
            };
            (*id, at)
        })
        .collect();
    let mut stack = ScrollStack::with_transforms(&painted_at, transforms);
    for item in &display_list.items {
        if let DisplayListItem::PushScrollFrame {
            clip_bounds,
            scroll_id,
            ..
        } = item
        {
            let offset = scroll_offsets.get(scroll_id).copied().unwrap_or((0.0, 0.0));
            // A split frame (pushed again after a box painted outside it,
            // `DisplayListGenerator::enter_scroll_chain`) is ONE frame:
            // shifting its clip once per push would move the pixels
            // twice as far as the content went.
            let already_shifted = out.iter().any(|(id, ..)| id == scroll_id);
            if let Some(delta) = scroll_offsets
                .get(scroll_id)
                .and_then(|o| moved(scroll_id, o))
                .filter(|_| !already_shifted)
            {
                // The clip is in the space around the frame: moved by the
                // frames open around it (read before stepping over the
                // push), and cut to what they let show. The memmove may only
                // move pixels the frame paints: past an enclosing clip lie
                // other boxes' pixels, which it would drag along.
                let projected = stack.on_screen(*clip_bounds.inner()).unwrap_or(UNBOUNDED);
                let clip = stack
                    .visible()
                    .map_or(projected, |outer| intersect_logical_rects(projected, outer));
                out.push((*scroll_id, clip, delta, offset));
            }
        }
        stack.step(item);
    }
    out
}

/// The complete FAST-PATH damage recipe for one scrolled frame, shared by
/// the shell (`headless/mod.rs`) and the e2e twin (`e2e/cpu_backend.rs`) so a
/// damage rule can never land on one side only — the scrollbar snap-back
/// ghost trail (2026-08-29) was exactly such a one-sided fix: the twin
/// repainted the dragged overlay ghost, the shell did not.
///
/// Eligibility is checked at the PREVIOUS offset too (the pixels being
/// dragged were composited there). On the fast path the region is memmoved,
/// the exposed strips become damage, and every overlay composited over the
/// frame (its own scrollbar, an open dropdown) is repainted at BOTH its
/// correct position and where its dragged ghost landed (`origin - delta`) —
/// an overlay that does not span the scroll axis (the vertical scrollbar
/// during a horizontal pan) otherwise keeps a delta-wide stale copy per
/// frame. Ineligible frames repaint their whole clip.
#[derive(Debug)]
pub struct ScrollShiftOutcome {
    /// Rects to re-raster.
    pub damage: Vec<LogicalRect>,
    /// Rects to present even though they were not re-rastered (the whole
    /// moved clip on the fast path).
    pub present_extra: Vec<LogicalRect>,
    /// The same as moves: what a presenter that can move its own pixels does instead of
    /// presenting `present_extra` ([`PresentMove`]).
    pub moves: Vec<PresentMove>,
}

/// In-place R<->B swap over `rects` (x, y, w, h in BUFFER pixels) of a
/// tightly packed 4-bytes-per-pixel buffer: the conversion between the CPU
/// renderer's R,G,B,A byte order and an ARGB8888 surface's B,G,R,A, used
/// where a compositor never advertises ABGR8888 (`KWin` at 8-bit).
///
/// The rects MAY OVERLAP (a scroll clip and the strip inside it; two moves
/// that cross). The swap is its own inverse, so swapping an overlap once per
/// rect would convert it twice, i.e. not at all. Each row therefore swaps the
/// UNION of the rects crossing it, exactly once.
pub fn swap_rb_in_rects(
    buf: &mut [u8],
    stride_bytes: usize,
    buf_height: usize,
    rects: &[(i32, i32, i32, i32)],
) {
    let row_px = stride_bytes / 4;
    let clamped: Vec<(usize, usize, usize, usize)> = rects
        .iter()
        .filter(|&&(_, _, w, h)| w > 0 && h > 0)
        .map(|&(x, y, w, h)| {
            (
                x.max(0) as usize,
                y.max(0) as usize,
                (x.saturating_add(w).max(0) as usize).min(row_px),
                (y.saturating_add(h).max(0) as usize).min(buf_height),
            )
        })
        .filter(|&(x0, y0, x1, y1)| x1 > x0 && y1 > y0)
        .collect();
    let Some(top) = clamped.iter().map(|r| r.1).min() else {
        return;
    };
    let bottom = clamped.iter().map(|r| r.3).max().unwrap_or(top);
    let mut spans: Vec<(usize, usize)> = Vec::with_capacity(clamped.len());
    for row in top..bottom {
        spans.clear();
        spans.extend(
            clamped
                .iter()
                .filter(|r| r.1 <= row && row < r.3)
                .map(|r| (r.0, r.2)),
        );
        spans.sort_unstable();
        let base = row * stride_bytes;
        let mut cursor = 0usize;
        for &(s0, s1) in &spans {
            // Skip what an earlier span on this row already swapped.
            for px in s0.max(cursor)..s1 {
                let o = base + px * 4;
                if o + 4 <= buf.len() {
                    buf.swap(o, o + 2);
                }
            }
            cursor = cursor.max(s1);
        }
    }
}

/// The BUFFER rects of a set of logical rects, snapped outward - what
/// [`swap_rb_in_rects`] wants from a caller that moved logical clips.
#[must_use]
pub fn logical_rects_to_buffer(
    rects: &[LogicalRect],
    dpi_factor: f32,
    buf_w: u32,
    buf_h: u32,
) -> Vec<(i32, i32, i32, i32)> {
    rects
        .iter()
        .filter_map(|r| {
            let x0 = ((r.origin.x * dpi_factor).floor() as i32).clamp(0, buf_w as i32);
            let y0 = ((r.origin.y * dpi_factor).floor() as i32).clamp(0, buf_h as i32);
            let x1 = (((r.origin.x + r.size.width) * dpi_factor).ceil() as i32)
                .clamp(0, buf_w as i32);
            let y1 = (((r.origin.y + r.size.height) * dpi_factor).ceil() as i32)
                .clamp(0, buf_h as i32);
            (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
        })
        .collect()
}

/// See [`ScrollShiftOutcome`].
///
/// `clip` is the frame's clip ON SCREEN and `scroll_offsets` the current
/// offsets of every frame - exactly what [`collect_scroll_shifts`] projected
/// the clip with. Both the fast-path check and the overlay list read every
/// item where it is painted, so a scroll box on a scrolled page, and a page
/// split around a fixed box, keep the memmove.
///
/// A move is a PURE BYTE MOVE: on a target in pool byte order (a native
/// ARGB8888 slot the commit swizzle converts in place) the moved pixels are
/// still in pool order afterwards, and it is the CALLER that converts the
/// union of everything it moved this frame back to renderer order, exactly
/// once. Converting per move double-converted wherever two moves overlapped
/// (two nested scrollers scrolling together, a layout blit crossing a scroll
/// clip) and painted that overlap with R and B swapped.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
pub fn execute_scroll_shift(
    pixmap: &mut AzulPixmap,
    display_list: &DisplayList,
    scroll_id: LocalScrollId,
    clip: &LogicalRect,
    delta: (f32, f32),
    offset: (f32, f32),
    dpi_factor: f32,
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> ScrollShiftOutcome {
    let mut damage = Vec::new();
    let mut present_extra = Vec::new();
    let mut moves = Vec::new();
    let prev_offset = (offset.0 - delta.0, offset.1 - delta.1);
    // The frame's pushes, found once for the check and for the overlays.
    let pushes = frame_pushes(display_list, scroll_id);
    if scroll_fast_path_eligible_with(
        display_list,
        &pushes,
        scroll_id,
        clip,
        offset,
        prev_offset,
        scroll_offsets,
        transforms,
    ) {
        let (strips, moved) = scroll_shift_region_moved(pixmap, clip, delta, offset, dpi_factor);
        moves.extend(moved);
        // Empty strips = the delta rounded to ZERO physical pixels: no
        // memmove ran, so nothing moved. The clip must then stay OUT of
        // present_extra - on the in-place
        // commit-swizzle path an extra rect is not "harmless over-coverage"
        // but a byte swap of pixels nobody wrote: AzWriter's caret blink
        // carried a stationary scroll clip here every frame, and each
        // present TOGGLED the whole document area R<->B (blue UI one frame,
        // brown the next - KDE Wayland session, 2026-08-29). The swizzle
        // contract: present_extra covers exactly what the shifter
        // unswizzled, never more.
        let moved = !strips.is_empty();
        damage.extend(strips);
        if moved {
            let overlays = pushes.first().map_or_else(Vec::new, |&(_, end)| {
                overlay_rects_after(display_list, scroll_id, end, clip, scroll_offsets, transforms)
            });
            for g in overlays {
                damage.push(g);
                let mut ghost = g;
                ghost.origin.x -= delta.0;
                ghost.origin.y -= delta.1;
                damage.push(ghost);
            }
            present_extra.push(*clip);
        }
    } else {
        damage.push(*clip);
    }
    ScrollShiftOutcome {
        damage,
        present_extra,
        moves,
    }
}

/// A view (`DisplayListItem::VirtualView`) whose content scrolled between
/// two frames and nothing else about it changed: the same child, box and
/// clip, at the same place on screen, outside any reference frame - only its
/// `content_offset` moved. Its pixels move like a scroll frame's
/// ([`execute_virtual_view_shift`]) and the list diff leaves the item to
/// this shift ([`view_only_scrolled`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewShift {
    /// The view's item in the new list.
    pub index: usize,
    /// The view's clip on screen.
    pub clip: LogicalRect,
    /// The move as a scroll delta (the old content offset minus the new):
    /// the content moved by its negative, like a scroll by `delta`.
    pub delta: (f32, f32),
    /// The new content offset as a scroll offset, for the shift's
    /// drift-free rounding.
    pub offset: (f32, f32),
}

/// Whether `new` is `old` with only its content scrolled: two views of one
/// child, box and clip whose `content_offset` differs, painted at the same
/// place (`same_place`) and in no reference frame. The rule the list diff and
/// [`collect_virtual_view_shifts`] share, so a view the diff does not damage
/// is one the shift moves (or damages).
#[must_use]
pub fn view_only_scrolled(
    old: &DisplayListItem,
    new: &DisplayListItem,
    same_place: bool,
    in_reference_frame: bool,
) -> bool {
    match (old, new) {
        (
            DisplayListItem::VirtualView {
                child_dom_id: oc,
                bounds: ob,
                clip_rect: oclip,
                content_offset: ooff,
            },
            DisplayListItem::VirtualView {
                child_dom_id: nc,
                bounds: nb,
                clip_rect: nclip,
                content_offset: noff,
            },
        ) => {
            same_place
                && !in_reference_frame
                && oc == nc
                && same_rect(ob.inner(), nb.inner())
                && same_rect(oclip.inner(), nclip.inner())
                && (ooff.x != noff.x || ooff.y != noff.y)
        }
        _ => false,
    }
}

/// Every view of two paired lists (same length, item by item) whose content
/// scrolled and nothing else ([`view_only_scrolled`]), with its clip on
/// screen. Lists of different lengths pair nothing: their changed views are
/// in the structural diff's window, which damages them.
#[must_use]
pub fn collect_virtual_view_shifts(
    old: &DisplayList,
    new: &DisplayList,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
) -> Vec<ViewShift> {
    let mut out = Vec::new();
    if old.items.len() != new.items.len() {
        return out;
    }
    // One list against itself has no view whose offset differs, and nothing after the new
    // list's last view is a view: the walk stops there (or does not start).
    let Some(&last_view) = new.frame_index().views().last() else {
        return out;
    };
    if core::ptr::eq(old, new) {
        return out;
    }
    let mut old_stack = ScrollStack::new(old_offsets);
    let mut new_stack = ScrollStack::new(new_offsets);
    let mut frames = 0usize;
    for (index, (o, n)) in old.items.iter().zip(&new.items).enumerate().take(last_view + 1) {
        let (old_at, new_at) = (old_stack.scrolled(), new_stack.scrolled());
        let visible = new_stack.visible();
        old_stack.step(o);
        new_stack.step(n);
        match n {
            DisplayListItem::PushReferenceFrame { .. } => frames += 1,
            DisplayListItem::PopReferenceFrame => frames = frames.saturating_sub(1),
            _ => {}
        }
        let same_place = old_at == new_at;
        if !view_only_scrolled(o, n, same_place, frames > 0) {
            continue;
        }
        let (
            DisplayListItem::VirtualView { content_offset: ooff, .. },
            DisplayListItem::VirtualView {
                content_offset: noff,
                bounds,
                ..
            },
        ) = (o, n)
        else {
            continue;
        };
        // The raster clips a view's content to its box (`bounds`), not to
        // its `clip_rect`: moving pixels in a wider rect would drag what is
        // around the view.
        let own = moved_by(*bounds.inner(), new_at);
        let clip = visible.map_or(own, |outer| intersect_logical_rects(own, outer));
        if clip.size.width <= 0.0 || clip.size.height <= 0.0 {
            continue;
        }
        out.push(ViewShift {
            index,
            clip,
            delta: (ooff.x - noff.x, ooff.y - noff.y),
            offset: (-noff.x, -noff.y),
        });
    }
    out
}

/// Present a view's scroll ([`ViewShift`]) in `pixmap`, which holds the
/// frame before: move the pixels still visible and damage the strip that
/// came into view, plus whatever is painted over the view (the move dragged
/// it). Without a move - a delta of a fraction of a device pixel (the moved
/// content would land off its pixel grid), or a view whose content has gaps
/// over a backdrop that would show the drag - the view's whole clip is
/// damaged instead.
///
/// `views` are the child lists by `child_dom_id`
/// (`CpuRenderState::virtual_view_display_lists`).
#[must_use]
pub fn execute_virtual_view_shift(
    pixmap: &mut AzulPixmap,
    display_list: &DisplayList,
    views: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    shift: &ViewShift,
    dpi_factor: f32,
    scroll_offsets: &ScrollOffsetMap,
) -> ScrollShiftOutcome {
    execute_virtual_view_shift_with(
        pixmap,
        display_list,
        views,
        shift,
        dpi_factor,
        scroll_offsets,
        &HashMap::new(),
    )
}

/// An item that has bounds and paints nothing: no overlay to repaint after a move of the
/// pixels under it (A2-cpu-19: a hit-test area over a view made every pan repaint the view).
const fn paints_nothing(item: &DisplayListItem) -> bool {
    matches!(
        item,
        DisplayListItem::HitTestArea { .. }
            | DisplayListItem::TextLayout { .. }
            | DisplayListItem::WebView { .. }
    )
}

/// [`execute_virtual_view_shift`] with the live matrices of the window's frames
/// (`transforms`, by key): an opaque fill of the child covers the view only where it is
/// painted, and inside a frame that is not the identity it is painted elsewhere than it is
/// laid out (A2-cpu-27).
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn execute_virtual_view_shift_with(
    pixmap: &mut AzulPixmap,
    display_list: &DisplayList,
    views: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    shift: &ViewShift,
    dpi_factor: f32,
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> ScrollShiftOutcome {
    execute_virtual_view_shift_switched(
        pixmap,
        display_list,
        views,
        shift,
        dpi_factor,
        scroll_offsets,
        transforms,
        PaintSwitches::default(),
    )
}

/// [`execute_virtual_view_shift_with`] under the knobs of a window (`switches`: its trace).
#[must_use]
#[allow(clippy::implicit_hasher)]
pub fn execute_virtual_view_shift_switched(
    pixmap: &mut AzulPixmap,
    display_list: &DisplayList,
    views: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    shift: &ViewShift,
    dpi_factor: f32,
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
    switches: PaintSwitches,
) -> ScrollShiftOutcome {
    let whole = ScrollShiftOutcome {
        damage: vec![shift.clip],
        present_extra: Vec::new(),
        moves: Vec::new(),
    };
    let device = |v: f32| v * dpi_factor;
    let integral = |v: f32| (device(v) - device(v).round()).abs() < 1e-3;
    // A move by whole device pixels keeps every pixel's phase, wherever the
    // content's origin falls: only the move must be whole (a view's content
    // offset is its materialized window's origin minus the scroll, rarely a
    // whole pixel - requiring it whole sent every wheel step of AzDrive's
    // folder to a repaint of the view).
    // A2-cpu-07: and both OFFSETS must be whole, not only their difference. The pixels move by
    // `round(new dpi) - round(prev dpi)` (`scroll_shift_region`), which is the delta only then:
    // from 10.4999 to 13.5004 the delta is 3.0005 (whole within 1e-3) and the move 14 - 10 = 4,
    // one pixel more than the content moved. Views' offsets are snapped to the device grid by
    // their producer (A2-cpu-13), so a pan still moves; an offset off the grid repaints.
    let prev_offset = (shift.offset.0 - shift.delta.0, shift.offset.1 - shift.delta.1);
    let on_the_grid = [shift.offset.0, shift.offset.1, prev_offset.0, prev_offset.1]
        .iter()
        .all(|v| integral(*v));
    if !integral(shift.delta.0) || !integral(shift.delta.1) || !on_the_grid {
        if switches.blit_debug {
            eprintln!(
                "[viewshift] delta {:?} or offset {:?} is no whole device pixel",
                shift.delta, shift.offset
            );
        }
        return whole;
    }
    let items = &display_list.items;
    let Some(DisplayListItem::VirtualView {
        child_dom_id,
        bounds,
        ..
    }) = items.get(shift.index)
    else {
        return whole;
    };
    // Where the view's item is painted from: the frames around it. With the live matrices of
    // the reference frames, for what is painted OVER the view below (A1-36).
    let mut stack = ScrollStack::with_transforms(scroll_offsets, transforms);
    for it in &items[..shift.index] {
        stack.step(it);
    }
    let around = stack.scrolled();
    // (a) The content covers the clip opaquely at both offsets: nothing
    // behind it can show. A child item is painted at its own rect + the
    // view's origin - the content's scroll offset (`offset`).
    let covered = views.get(child_dom_id).is_some_and(|child| {
        // The child's opaque fills are found once for the list (its index), not by
        // reading the whole child list again on every pan frame.
        // Only the fills that are painted where they are laid out: in no frame, or in
        // frames whose live matrix (a key without a value: the push's own) is the identity.
        let laid_out_in_place = |frames: &[usize]| {
            frames.iter().all(|push| match child.items.get(*push) {
                Some(DisplayListItem::PushReferenceFrame { transform_key, initial_transform, .. }) => {
                    is_identity_2d(transforms.get(&transform_key.id).map_or(&initial_transform.m, |t| &t.m))
                }
                _ => false,
            })
        };
        // Where they are painted at the NEW offset.
        let fills: Vec<LogicalRect> = child
            .frame_index()
            .opaque_fills_in_frames()
            .filter(|(_, frames)| laid_out_in_place(frames))
            .map(|(r, _)| r)
            .map(|r| {
                moved_by(
                    *r,
                    (
                        around.0 - bounds.inner().origin.x + shift.offset.0,
                        around.1 - bounds.inner().origin.y + shift.offset.1,
                    ),
                )
            })
            .collect();
        // At the PREVIOUS offset (`offset - delta`) every fill was `delta` further right and
        // down: they covered the clip then if these cover the clip moved `delta` left and up.
        // One list of fills for both questions, not one built per question per pan frame.
        rect_covered_by(&shift.clip, &fills)
            && rect_covered_by(&moved_by(shift.clip, shift.delta), &fills)
    });
    // What is painted before the view is read only when the content does not cover it: each
    // item with the offset the frames around it paint it at. One inside a frame that turns
    // or scales it, over the clip, cannot be told from a flat fill: the view is repainted.
    let backdrop_ok = covered || {
        let mut behind = ScrollStack::with_transforms(scroll_offsets, transforms);
        let mut backdrop: Vec<(&DisplayListItem, (f32, f32))> = Vec::with_capacity(shift.index);
        let mut turned_over_the_clip = false;
        for (index, it) in items[..shift.index].iter().enumerate() {
            if let Some(at) = behind.placement() {
                backdrop.push((it, at));
            } else {
                // (A run's ink as the list knows it, A3-core-26.)
                let turned = display_list.visual_bounds_of(index).map(|b| behind.on_screen(b));
                if turned.is_some_and(|b| b.is_none_or(|b| rects_overlap(&b, &shift.clip))) {
                    turned_over_the_clip = true;
                    break;
                }
            }
            behind.step(it);
        }
        !turned_over_the_clip && backdrop_drags_invisibly(&backdrop, &shift.clip)
    };
    if switches.blit_debug {
        eprintln!(
            "[viewshift] clip={:?} delta={:?} covered={covered} backdrop_ok={backdrop_ok}",
            shift.clip, shift.delta
        );
    }
    if !backdrop_ok {
        return whole;
    }
    let (strips, moved) =
        scroll_shift_region_moved(pixmap, &shift.clip, shift.delta, shift.offset, dpi_factor);
    if strips.is_empty() {
        // The delta rounded to no device pixel: nothing moved.
        return ScrollShiftOutcome {
            damage: Vec::new(),
            present_extra: Vec::new(),
            moves: Vec::new(),
        };
    }
    let mut damage = strips;
    // Painted over the view after its item: dragged by the move. Repainted
    // where it is and where the move left it.
    let (cx1, cy1) = (
        shift.clip.origin.x + shift.clip.size.width,
        shift.clip.origin.y + shift.clip.size.height,
    );
    for (after, it) in items[shift.index + 1..].iter().enumerate() {
        // Where the item is PAINTED, read before stepping over it: through the scroll frames
        // AND the reference frames around it, with their live matrices (A1-36). A panel
        // placed by `transform` was repainted where it is laid out while the move dragged it
        // where it is painted, and smeared by the delta every pan frame. Through a matrix
        // with perspective it can be anywhere: the whole clip.
        let painted = if it.is_state_management() || paints_nothing(it) {
            None
        } else {
            // (A run's ink as the list knows it, A3-core-26: the end of a wide glyph over the
            // view is dragged by the move like the rest of the run.)
            display_list
                .visual_bounds_of(shift.index + 1 + after)
                .or_else(|| it.bounds())
                .map(|b| stack.on_screen(b).unwrap_or(UNBOUNDED))
        };
        stack.step(it);
        let Some(b) = painted else {
            continue;
        };
        let ix = b.origin.x.max(shift.clip.origin.x);
        let iy = b.origin.y.max(shift.clip.origin.y);
        let ix1 = (b.origin.x + b.size.width).min(cx1);
        let iy1 = (b.origin.y + b.size.height).min(cy1);
        if ix1 > ix && iy1 > iy {
            let over = LogicalRect::new(
                LogicalPosition::new(ix, iy),
                LogicalSize::new(ix1 - ix, iy1 - iy),
            );
            damage.push(over);
            damage.push(intersect_logical_rects(
                moved_by(over, shift.delta),
                shift.clip,
            ));
        }
    }
    ScrollShiftOutcome {
        damage,
        present_extra: vec![shift.clip],
        moves: moved.into_iter().collect(),
    }
}

/// [`overlay_rects_after_frame_in`] with no other frame's offset known: every
/// item is taken where its display-list bounds and the matrices baked into
/// its reference frames put it.
#[must_use]
pub fn overlay_rects_after_frame(
    display_list: &DisplayList,
    scroll_id: LocalScrollId,
    clip_bounds: &LogicalRect,
) -> Vec<LogicalRect> {
    overlay_rects_after_frame_in(
        display_list,
        scroll_id,
        clip_bounds,
        &ScrollOffsetMap::new(),
        &HashMap::new(),
    )
}

/// Clip-intersected ON-SCREEN bounds of every item painted AFTER scroll
/// frame `scroll_id`'s first `PopScrollFrame` that STRICTLY overlaps
/// `clip_bounds` (the frame's clip on screen).
///
/// Anything composited over the frame inside its clip (the frame's own
/// scrollbar, an open dropdown/context menu/tooltip, a sibling's box-shadow,
/// a fixed header between the halves of a split frame) gets DRAGGED by the
/// `scroll_shift_region` memmove. Rather than making such frames ineligible
/// for the fast path (a scrollbar would disable it for every scroll
/// container), the caller adds these rects to the damage set so the dragged
/// pixels are simply repainted after the shift.
///
/// Each item is placed where it paints, shadow and all, by the frames open
/// around it (`scroll_offsets`, the map the clip was projected with, and the
/// live `transforms` of the reference frames): a scroll box's own bar on a
/// scrolled page is repainted where the page paints it, a box moved over the
/// frame by its transform where it is moved to. What a LATER push of the same
/// frame paints is not an overlay: it moved with the frame, by the same
/// memmove. Counted as overlays, the cards after a fixed header - most of a
/// page - were repainted on every scroll step.
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
#[must_use]
#[allow(clippy::implicit_hasher)] // internal call sites all use std hasher
pub fn overlay_rects_after_frame_in(
    display_list: &DisplayList,
    scroll_id: LocalScrollId,
    clip_bounds: &LogicalRect,
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> Vec<LogicalRect> {
    let Some(&(_, end)) = frame_pushes(display_list, scroll_id).first() else {
        return Vec::new();
    };
    overlay_rects_after(display_list, scroll_id, end, clip_bounds, scroll_offsets, transforms)
}

/// [`overlay_rects_after_frame_in`] for a frame whose first pop is at `end` (the caller found
/// its pushes).
#[allow(clippy::implicit_hasher)]
fn overlay_rects_after(
    display_list: &DisplayList,
    scroll_id: LocalScrollId,
    end: usize,
    clip_bounds: &LogicalRect,
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> Vec<LogicalRect> {
    overlay_rects_after_counted(display_list, scroll_id, end, clip_bounds, scroll_offsets, transforms).0
}

/// [`overlay_rects_after`] with how many items it read the bounds of: what a test pins to say
/// the scan asks for the bounds of what is painted after the frame and not of every item.
#[allow(clippy::implicit_hasher)]
fn overlay_rects_after_counted(
    display_list: &DisplayList,
    scroll_id: LocalScrollId,
    end: usize,
    clip_bounds: &LogicalRect,
    scroll_offsets: &ScrollOffsetMap,
    transforms: &HashMap<usize, azul_core::transform::ComputedTransform3D>,
) -> (Vec<LogicalRect>, u64) {
    let mut out = Vec::new();
    let mut bounds_read = 0_u64;
    let cx1 = clip_bounds.origin.x + clip_bounds.size.width;
    let cy1 = clip_bounds.origin.y + clip_bounds.size.height;
    let mut stack = ScrollStack::with_transforms(scroll_offsets, transforms);
    let index = display_list.frame_index();
    // In front of the frame's end nothing is an overlay: the pushes and pops alone count.
    let before = index.stage().iter().copied().take_while(|&i| i < end);
    for i in before.chain(end.min(display_list.items.len())..display_list.items.len()) {
        let it = &display_list.items[i];
        let moved_with_the_frame = stack.is_open(scroll_id);
        // Where the item paints, shadow and all, read before stepping over it - for an item
        // that can be an overlay. The bounds of EVERY item were read first and the test came
        // after: the pen bounds of every text run of the page, on every scroll step, for the
        // few items painted after the frame.
        let can_be_one =
            i >= end && !moved_with_the_frame && !it.is_state_management() && !paints_nothing(it);
        let on_screen = if can_be_one {
            bounds_read += 1;
            // (A run's ink as the list knows it, A3-core-26.)
            display_list.visual_bounds_of(i).map(|b| stack.on_screen(b).unwrap_or(UNBOUNDED))
        } else {
            None
        };
        stack.step(it);
        let Some(b) = on_screen else { continue };
        // STRICT overlap: merely touching shares no pixels with the clip and
        // cannot be dragged.
        let ix = b.origin.x.max(clip_bounds.origin.x);
        let iy = b.origin.y.max(clip_bounds.origin.y);
        let ix1 = (b.origin.x + b.size.width).min(cx1);
        let iy1 = (b.origin.y + b.size.height).min(cy1);
        if ix1 > ix && iy1 > iy {
            out.push(LogicalRect {
                origin: LogicalPosition { x: ix, y: iy },
                size: LogicalSize {
                    width: ix1 - ix,
                    height: iy1 - iy,
                },
            });
        }
    }
    (out, bounds_read)
}

/// If `it` is a fully-opaque, square-cornered rectangle fill, its bounds.
fn opaque_fill_rect(it: &DisplayListItem) -> Option<LogicalRect> {
    match it {
        DisplayListItem::Rect {
            bounds,
            color,
            border_radius,
        } if color.a == 255 && border_radius.is_zero() => Some(*bounds.inner()),
        _ => None,
    }
}

/// True if every ~4px sample of `target` lies inside some rect in `covers`.
/// Point-sampled so sub-4px gaps (imperceptible if dragged) don't force a full
/// repaint; empty `covers` → not covered.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma;
                                   // keep explicit a*b+c
fn rect_covered_by(target: &LogicalRect, covers: &[LogicalRect]) -> bool {
    if covers.is_empty() {
        return false;
    }
    // One fill over all of the target (a map's ground, a page's background): no sampling.
    let (tx1, ty1) = (
        target.origin.x + target.size.width,
        target.origin.y + target.size.height,
    );
    if covers.iter().any(|r| {
        r.origin.x <= target.origin.x
            && r.origin.y <= target.origin.y
            && r.origin.x + r.size.width >= tx1
            && r.origin.y + r.size.height >= ty1
    }) {
        return true;
    }
    // Otherwise sampled, each row against the fills that cross it alone (every sample was
    // tested against every fill: 220,000 samples of a 2510 x 1402 view times the fills).
    let step = 4.0_f32;
    let x0 = target.origin.x;
    let y0 = target.origin.y;
    let x1 = x0 + target.size.width;
    let y1 = y0 + target.size.height;
    let mut y = y0 + step * 0.5;
    let mut on_row: Vec<(f32, f32)> = Vec::new();
    #[allow(clippy::while_float)]
    // intentional bounded float loop (angle-wrap / pixel-step); an integer counter would be
    // artificial
    while y < y1 {
        on_row.clear();
        on_row.extend(
            covers
                .iter()
                .filter(|r| y >= r.origin.y && y < r.origin.y + r.size.height)
                .map(|r| (r.origin.x, r.origin.x + r.size.width)),
        );
        let mut x = x0 + step * 0.5;
        #[allow(clippy::while_float)]
        // intentional bounded float loop (angle-wrap / pixel-step); an integer counter would be
        // artificial
        while x < x1 {
            let inside = on_row.iter().any(|(left, right)| x >= *left && x < *right);
            if !inside {
                return false;
            }
            x += step;
        }
        y += step;
    }
    true
}

/// Apply CSS filters to a pixbuf at composite time.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
pub fn apply_layer_filters(
    pixmap: &mut AzulPixmap,
    filters: &[StyleFilter],
    dpi_factor: f32,
) {
    // `composite()` combines the chain's result so far with the SOURCE
    // graphic - the layer as it was before the first filter - so that has to
    // be kept aside. Only when a composite asks for it: the copy is a whole
    // layer.
    let source: Option<Vec<u8>> = filters
        .iter()
        .any(|f| matches!(f, StyleFilter::Composite(_)))
        .then(|| pixmap.data.to_vec());
    for filter in filters {
        match filter {
            // `flood()` REPLACES every pixel with the colour (WebRender's
            // semantics). On its own it paints the layer's whole box; a tint
            // follows it with `composite(in)`.
            StyleFilter::Flood(c) => {
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    chunk[0] = c.r;
                    chunk[1] = c.g;
                    chunk[2] = c.b;
                    chunk[3] = c.a;
                }
            }
            StyleFilter::Composite(op) => {
                if let Some(source) = source.as_deref() {
                    composite_with_source(pixmap, source, *op);
                }
            }
            StyleFilter::Blur(blur) => {
                let rx = blur
                    .width
                    .to_pixels_internal(0.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE)
                    * dpi_factor;
                let ry = blur
                    .height
                    .to_pixels_internal(0.0, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE)
                    * dpi_factor;
                let radius = f32::midpoint(rx, ry).ceil() as u32;
                if radius > 0 {
                    let w = pixmap.width;
                    let h = pixmap.height;
                    let stride = (w * 4) as i32;
                    let mut ra = unsafe {
                        RowAccessor::new_with_buf(pixmap.data.as_mut_ptr(), w, h, stride)
                    };
                    stack_blur_rgba32(&mut ra, radius, radius);
                }
            }
            StyleFilter::Opacity(pct) => {
                let op = (pct.normalized() * 255.0).clamp(0.0, 255.0) as u32;
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    chunk[3] = ((u32::from(chunk[3]) * op) / 255) as u8;
                }
            }
            StyleFilter::Grayscale(pct) => {
                let amount = pct.normalized().clamp(0.0, 1.0);
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    let r = f32::from(chunk[0]);
                    let g = f32::from(chunk[1]);
                    let b = f32::from(chunk[2]);
                    let gray = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    chunk[0] = (r + (gray - r) * amount).clamp(0.0, 255.0) as u8;
                    chunk[1] = (g + (gray - g) * amount).clamp(0.0, 255.0) as u8;
                    chunk[2] = (b + (gray - b) * amount).clamp(0.0, 255.0) as u8;
                }
            }
            StyleFilter::Brightness(pct) => {
                let factor = pct.normalized().max(0.0);
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    chunk[0] = (f32::from(chunk[0]) * factor).clamp(0.0, 255.0) as u8;
                    chunk[1] = (f32::from(chunk[1]) * factor).clamp(0.0, 255.0) as u8;
                    chunk[2] = (f32::from(chunk[2]) * factor).clamp(0.0, 255.0) as u8;
                }
            }
            StyleFilter::Contrast(pct) => {
                let factor = pct.normalized().max(0.0);
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    chunk[0] = ((((f32::from(chunk[0]) / 255.0) - 0.5) * factor + 0.5) * 255.0)
                        .clamp(0.0, 255.0) as u8;
                    chunk[1] = ((((f32::from(chunk[1]) / 255.0) - 0.5) * factor + 0.5) * 255.0)
                        .clamp(0.0, 255.0) as u8;
                    chunk[2] = ((((f32::from(chunk[2]) / 255.0) - 0.5) * factor + 0.5) * 255.0)
                        .clamp(0.0, 255.0) as u8;
                }
            }
            StyleFilter::Invert(pct) => {
                let amount = pct.normalized().clamp(0.0, 1.0);
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    chunk[0] = (f32::from(chunk[0]) + (255.0 - 2.0 * f32::from(chunk[0])) * amount)
                        .clamp(0.0, 255.0) as u8;
                    chunk[1] = (f32::from(chunk[1]) + (255.0 - 2.0 * f32::from(chunk[1])) * amount)
                        .clamp(0.0, 255.0) as u8;
                    chunk[2] = (f32::from(chunk[2]) + (255.0 - 2.0 * f32::from(chunk[2])) * amount)
                        .clamp(0.0, 255.0) as u8;
                }
            }
            StyleFilter::Sepia(pct) => {
                let amount = pct.normalized().clamp(0.0, 1.0);
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    let r = f32::from(chunk[0]);
                    let g = f32::from(chunk[1]);
                    let b = f32::from(chunk[2]);
                    let sr = (0.393 * r + 0.769 * g + 0.189 * b).min(255.0);
                    let sg = (0.349 * r + 0.686 * g + 0.168 * b).min(255.0);
                    let sb = (0.272 * r + 0.534 * g + 0.131 * b).min(255.0);
                    chunk[0] = (r + (sr - r) * amount).clamp(0.0, 255.0) as u8;
                    chunk[1] = (g + (sg - g) * amount).clamp(0.0, 255.0) as u8;
                    chunk[2] = (b + (sb - b) * amount).clamp(0.0, 255.0) as u8;
                }
            }
            StyleFilter::Saturate(pct) => {
                let s = pct.normalized().max(0.0);
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    let r = f32::from(chunk[0]);
                    let g = f32::from(chunk[1]);
                    let b = f32::from(chunk[2]);
                    let gray = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    chunk[0] = (gray + (r - gray) * s).clamp(0.0, 255.0) as u8;
                    chunk[1] = (gray + (g - gray) * s).clamp(0.0, 255.0) as u8;
                    chunk[2] = (gray + (b - gray) * s).clamp(0.0, 255.0) as u8;
                }
            }
            StyleFilter::HueRotate(angle) => {
                let rad = angle.to_degrees().to_radians();
                let cos_a = rad.cos();
                let sin_a = rad.sin();
                for chunk in pixmap.data.as_chunks_mut::<4>().0 {
                    let r = f32::from(chunk[0]);
                    let g = f32::from(chunk[1]);
                    let b = f32::from(chunk[2]);
                    let nr = (0.213 + 0.787 * cos_a - 0.213 * sin_a) * r
                        + (0.715 - 0.715 * cos_a - 0.715 * sin_a) * g
                        + (0.072 - 0.072 * cos_a + 0.928 * sin_a) * b;
                    let ng = (0.213 - 0.213 * cos_a + 0.143 * sin_a) * r
                        + (0.715 + 0.285 * cos_a + 0.140 * sin_a) * g
                        + (0.072 - 0.072 * cos_a - 0.283 * sin_a) * b;
                    let nb = (0.213 - 0.213 * cos_a - 0.787 * sin_a) * r
                        + (0.715 - 0.715 * cos_a + 0.715 * sin_a) * g
                        + (0.072 + 0.928 * cos_a + 0.072 * sin_a) * b;
                    chunk[0] = nr.clamp(0.0, 255.0) as u8;
                    chunk[1] = ng.clamp(0.0, 255.0) as u8;
                    chunk[2] = nb.clamp(0.0, 255.0) as u8;
                }
            }
            _ => {} /* Blend, ColorMatrix, DropShadow, ComponentTransfer, Offset not yet
                     * implemented */
        }
    }
}

/// `composite(op)`: the chain's result so far (`A`, in `pixmap`) combined
/// with the source graphic (`B`) by the Porter-Duff operator `op`, as SVG's
/// `feComposite in=<result> in2=SourceGraphic` does.
///
/// Straight (unpremultiplied) RGBA in and out, like every other filter here;
/// the operators are applied on premultiplied values in between.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names
)] // bounded colour math
fn composite_with_source(
    pixmap: &mut AzulPixmap,
    source: &[u8],
    op: azul_css::props::style::filter::StyleCompositeFilter,
) {
    use azul_css::props::style::filter::StyleCompositeFilter as Op;

    for (a_px, b_px) in pixmap
        .data
        .as_chunks_mut::<4>().0.iter_mut()
        .zip(source.as_chunks::<4>().0.iter())
    {
        let unit = |v: u8| f32::from(v) / 255.0;
        let (aa, ba) = (unit(a_px[3]), unit(b_px[3]));
        // premultiplied colour channels
        let ac = [unit(a_px[0]) * aa, unit(a_px[1]) * aa, unit(a_px[2]) * aa];
        let bc = [unit(b_px[0]) * ba, unit(b_px[1]) * ba, unit(b_px[2]) * ba];
        // (factor on A, factor on B) for the Porter-Duff operators
        let (out_c, out_a): ([f32; 3], f32) = match op {
            Op::Arithmetic(k) => {
                let (k1, k2, k3, k4) = (k.k1.get(), k.k2.get(), k.k3.get(), k.k4.get());
                let f = |a: f32, b: f32| (k1 * a * b + k2 * a + k3 * b + k4).clamp(0.0, 1.0);
                let out_a = f(aa, ba);
                (
                    [
                        f(ac[0], bc[0]).min(out_a),
                        f(ac[1], bc[1]).min(out_a),
                        f(ac[2], bc[2]).min(out_a),
                    ],
                    out_a,
                )
            }
            Op::Lighter => {
                let out_a = (aa + ba).min(1.0);
                (
                    [
                        (ac[0] + bc[0]).min(out_a),
                        (ac[1] + bc[1]).min(out_a),
                        (ac[2] + bc[2]).min(out_a),
                    ],
                    out_a,
                )
            }
            _ => {
                let (fa, fb) = match op {
                    Op::Over => (1.0, 1.0 - aa),
                    Op::In => (ba, 0.0),
                    Op::Out => (1.0 - ba, 0.0),
                    Op::Atop => (ba, 1.0 - aa),
                    Op::Xor => (1.0 - ba, 1.0 - aa),
                    Op::Lighter | Op::Arithmetic(_) => (1.0, 1.0),
                };
                (
                    [
                        ac[0] * fa + bc[0] * fb,
                        ac[1] * fa + bc[1] * fb,
                        ac[2] * fa + bc[2] * fb,
                    ],
                    aa * fa + ba * fb,
                )
            }
        };
        let to_u8 = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
        if out_a <= 0.0 {
            a_px.copy_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        a_px[0] = to_u8(out_c[0] / out_a);
        a_px[1] = to_u8(out_c[1] / out_a);
        a_px[2] = to_u8(out_c[2] / out_a);
        a_px[3] = to_u8(out_a);
    }
}

/// Render a range of display list items into a layer pixbuf,
/// offsetting coordinates by the layer's origin.
fn render_display_list_range(
    display_list: &DisplayList,
    pixmap: &mut AzulPixmap,
    start: usize,
    end: usize,
    // Index ranges (start..end) that belong to CHILD layers (nested scroll
    // frames / opacity / transform groups). Those items render into the child's
    // OWN pixbuf, so they must be skipped here — otherwise they're drawn twice
    // (once in this layer at absolute coords AND once in the child layer),
    // which produced overlapping / ghosted text in overflow:scroll content.
    skip_ranges: &[(usize, usize)],
    offset_x: f32,
    offset_y: f32,
    dpi_factor: f32,
    renderer_resources: &RendererResources,
    font_manager: &FontManager<FontRef>,
    glyph_cache: &mut GlyphCache,
    render_state: &CpuRenderState,
    // The layer is blended into the pixels below when it is composited (an opacity under 1, in
    // it or in a layer around it): text in it is grayscale, as in the group of a flat walk.
    blended: bool,
) -> Result<(), String> {
    let mut transform_stack = vec![TransAffine::new()];
    let mut clip_stack: Vec<Option<AzRect>> = vec![None];
    let mut real_clip_stack: Vec<Option<AzRect>> = vec![None];
    let mut mask_stack: Vec<MaskEntry> = Vec::new();
    if blended {
        mask_stack.push(MaskEntry::BlendedLayer);
    }
    let mut surfaces: Vec<AzulPixmap> = Vec::new();
    // Apply the layer origin offset: content is translated by -(offset_x,offset_y)
    // so it's rendered RELATIVE to this layer's pixbuf origin (which is then
    // composited back at +layer_origin). The renderer translates positions by
    // `pos - scroll_offset`, so seeding the scroll-offset stack with the layer
    // origin achieves the relative placement. Previously offset_x/offset_y were
    // ignored, so child layers were double-offset (content drawn at absolute
    // coords then composited at +origin) — text fell to the bottom of the box.
    let mut scroll_offset_stack: Vec<(f32, f32)> = vec![(offset_x, offset_y)];
    let mut text_shadow_stack: Vec<azul_css::props::style::box_shadow::StyleBoxShadow> = Vec::new();

    // The child ranges in list order (they are disjoint: direct children), with a cursor on
    // the next one - not every range asked for every item (17,495 x 2,118 tests for a root
    // with a layer per turned frame, A1-39).
    let mut skips = skip_ranges.to_vec();
    skips.sort_unstable();
    let mut next_skip = 0usize;
    let mut i = start;
    while i < end {
        // Skip items rendered by a child layer (see skip_ranges doc above).
        while skips.get(next_skip).is_some_and(|&(_, e)| e <= i) {
            next_skip += 1;
        }
        if let Some(&(s, e)) = skips.get(next_skip) {
            if i >= s && i < e {
                i = e;
                continue;
            }
        }
        let index_of_item = i;
        i += 1;
        let i = index_of_item;
        let bound_item = item_with_bound_color(&display_list.items[i], display_list.color_binding(i), render_state);
        let item = &*bound_item;
        render_single_item(
            item,
            display_list.uniform_text_bgs.get(i).copied().flatten(),
            // A text run: its ink as the list knows it, as the flat walk hands it to the
            // `Text` arm (A3-core-26; the item alone has an estimate). Else a frame's extent
            // with the frames inside it where their live matrices paint them, as the flat
            // walk takes it (A1-60).
            if matches!(item, DisplayListItem::Text { .. }) {
                display_list.text_ink_at(i).and_then(|_| display_list.visual_bounds_of(i))
            } else {
                display_list
                    .frame_index()
                    .extent_with(&display_list.items, i, &render_state.transforms)
                    .or_else(|| reference_frame_extent(display_list, i))
            },
            pixmap,
            dpi_factor,
            renderer_resources,
            font_manager,
            glyph_cache,
            &mut transform_stack,
            &mut clip_stack,
            &mut real_clip_stack,
            &mut mask_stack,
            &mut surfaces,
            &mut scroll_offset_stack,
            &mut text_shadow_stack,
            render_state,
        )?;
    }

    Ok(())
}

// ============================================================================
// AzulPixmap — replacement for tiny_skia::Pixmap
// ============================================================================

/// Round-3 translate hint: a mismatching item pair whose OLD geometry
/// translated by `delta` equals the NEW one, and whose old bounds sit
/// inside `region_old`, is a MOVE — collected into the returned moved
/// union instead of damage. The caller blits that union by `delta` and
/// repaints only the rest. See `items_equal_translated`.
#[derive(Debug, Clone, Copy)]
pub struct TranslateHint {
    pub delta: (f32, f32),
    pub region_old: LogicalRect,
}

/// Decide whether a layout patch's move may be presented as a BLIT.
///
/// Extracted so the real backend and the e2e harness make the same decision
/// from the same inputs. They did not: `dll/.../headless/mod.rs` had this logic
/// inline and `layout/src/e2e/cpu_backend.rs` had none of it — zero mentions of
/// `TranslateHint`, `dominant_delta` or the already-shifted guard. The harness
/// therefore could not execute the blit path AT ALL, which is where the
/// "typing does not repaint" bug lives: a stale hint blits the previous frame
/// by `dominant_delta`, so the damage rect is right and the pixels under it are
/// the old ones, translated.
///
/// The conditions, all of which must hold:
/// - the dominant delta is INTEGRAL in physical pixels; a fractional blit would change every
///   subpixel phase, so those frames must re-render
/// - it actually moved at least one physical pixel
/// - the previous frame's pixels are trustworthy (`can_reuse_previous_frame`)
/// - this display list has not already been shifted, which is what `already_shifted` carries (a
///   buffers-held retry would shift twice)
#[must_use]
pub fn translate_hint_for_patch(
    last_patch_move: Option<&crate::solver3::display_list::PatchMoveSummary>,
    dpi_factor: f32,
    can_reuse_previous_frame: bool,
    already_shifted: bool,
    any_scroll_nonzero: bool,
) -> Option<(TranslateHint, Vec<LogicalRect>)> {
    // The mover rects/regions come from `compute_patch_move_summary` in
    // CONTENT space - no scroll projection exists on that producer. At zero
    // scroll the spaces coincide; with any active offset a blit would memmove
    // the wrong pixels (garbled bands during a scrolled resize). Until the
    // producer projects through the scroll chain, a scrolled window falls
    // back to plain damage.
    if any_scroll_nonzero {
        return None;
    }
    let m = last_patch_move?;
    let px = m.dominant_delta.x * dpi_factor;
    let py = m.dominant_delta.y * dpi_factor;
    let integral = (px - px.round()).abs() < 0.001 && (py - py.round()).abs() < 0.001;
    let moved_any = px.round().abs() >= 1.0 || py.round().abs() >= 1.0;
    // A blit carries the pixels of the movers and repaints the exceptions. Movers that lie wholly
    // inside one exception carry nothing: what the blit moved is painted again over it, and its
    // regions would be reported as changed on screen for no gain.
    let inside_an_exception = |mover: &LogicalRect| {
        m.exceptions.iter().any(|exception| {
            exception.origin.x <= mover.origin.x + 0.5
                && exception.origin.y <= mover.origin.y + 0.5
                && exception.origin.x + exception.size.width + 0.5 >= mover.origin.x + mover.size.width
                && exception.origin.y + exception.size.height + 0.5 >= mover.origin.y + mover.size.height
        })
    };
    let carries_nothing = if m.mover_rects_old.is_empty() {
        inside_an_exception(&m.moved_region_old)
    } else {
        m.mover_rects_old.iter().all(inside_an_exception)
    };
    if integral && moved_any && can_reuse_previous_frame && !already_shifted && !carries_nothing {
        Some((
            TranslateHint {
                delta: (m.dominant_delta.x, m.dominant_delta.y),
                region_old: m.moved_region_old,
            },
            m.exceptions.clone(),
        ))
    } else {
        None
    }
}

/// What a present has found out about the frame by the time it asks whether
/// there is anything to draw at all ([`FrameChanges::is_idle`]).
///
/// ONE definition for BOTH presenters: the shells' `CpuBackend::render_frame`
/// (`dll/.../headless/mod.rs`) and the e2e twin
/// (`layout/src/e2e/cpu_backend.rs`). Each spelled the skip condition out by
/// hand, and the twin never got the term 6f705cd6f added to the shells - a
/// layout MOVE with an empty damage list is not an idle frame. A uniform
/// translation of every moved box (`justify-content: space-between` on two flex
/// items) was skipped there: the frame on screen stayed the old one, the report
/// said `FrameDamage::None`, and a fresh render differed in 36 000 px. Three
/// scenarios of the third `gen-e2e` batch read that as an engine bug the device
/// does not have.
///
/// Every field is required and there is no `Default`: a term added here is a
/// compile error in both callers until each fills it in, which is how the next
/// one cannot be missed by one of them. A field is `true` when that part of
/// the frame has something to do.
// Nine independent facts, each one its own reason to draw: a state machine or
// two-variant enums would only hide the one-`bool`-per-cause table the
// compile-error contract above relies on.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy)]
pub struct FrameChanges {
    /// The display-list diff found changed items, or could not tell (it gave
    /// `None`: a first frame, a shrink, a structural change - a full repaint).
    pub items: bool,
    /// A `VirtualView` whose content scrolled is moved or damaged after the
    /// target is acquired ([`collect_virtual_view_shifts`]).
    pub view_shifts: bool,
    /// The backing store changed size. Skipping would leave `last_frame` at the
    /// old dimensions while the compositor is already at the new ones, so the
    /// host would present a wrongly sized buffer.
    pub resized: bool,
    /// The newly exposed strip of a grown window ([`compute_resize_damage`]).
    pub resize_damage: bool,
    /// A scroll frame's offset changed ([`collect_scroll_shifts`]).
    pub scrolled: bool,
    /// A `VirtualView`'s child DOM changed in place ([`compute_virtual_view_damage`]).
    pub view_content: bool,
    /// A GPU-animated value moved without any item changing: scrollbar thumb,
    /// fade opacity, transform, bound colour.
    pub gpu_values: bool,
    /// An exit is retained and repaints every tick.
    pub zombies: bool,
    /// The item diff counted boxes as MOVED by the layout pass's delta
    /// (`compute_display_list_damage_live` returned a moved union). A move
    /// carries no damage: [`execute_translate_blit`] moves its pixels, and
    /// that only runs on a frame that is not skipped.
    pub layout_move: bool,
}

impl FrameChanges {
    /// Nothing to draw: the frame is skipped entirely, no pixel is written and
    /// the frame reports no damage.
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        let Self {
            items,
            view_shifts,
            resized,
            resize_damage,
            scrolled,
            view_content,
            gpu_values,
            zombies,
            layout_move,
        } = *self;
        !(items
            || view_shifts
            || resized
            || resize_damage
            || scrolled
            || view_content
            || gpu_values
            || zombies
            || layout_move)
    }
}

/// What [`execute_translate_blit`] produced: paint damage to merge, and
/// present-only regions (whole mover clips — every pixel in them changed on
/// screen even though only strips were rasterised).
#[derive(Debug, Default)]
pub struct TranslateBlitResult {
    pub damage: Vec<LogicalRect>,
    pub present_extra: Vec<LogicalRect>,
}

/// The order the movers of a layout move are blitted in, as indices into `mover_rects`.
///
/// A blit reads its mover's old rect and writes the rect `delta` away. One whose destination
/// reaches into the old rect of a mover that is not blitted yet destroys the pixels that mover has
/// still to carry: the two items `justify-content: center` slides by 90 px, at 0..60 and 60..120,
/// are such a pair - in list order the first one's blit wrote 90..150 over the second one's
/// source, and the second arrived at 150..210 holding the first one's red where a full redraw
/// paints its blue (1,200 pixels of the frame). The movers are disjoint, so there is always one
/// whose destination reaches no mover still waiting (the one furthest along the move): that one
/// goes first, and so on. Movers that do not constrain each other keep their list order; should the
/// movers ever overlap, so that no order exists, the rest go in list order.
///
/// A device pixel of slack on the destination: the blit snaps its clip to whole pixels, so a
/// destination that stops short of a source by less than one reaches it.
fn blit_order(mover_rects: &[LogicalRect], delta: (f32, f32), dpi_factor: f32) -> Vec<usize> {
    let count = mover_rects.len();
    let slack = 1.0 / dpi_factor.max(f32::EPSILON);
    // Does the blit of mover `i` write over (part of) the old rect of mover `j`?
    let clobbers = |i: usize, j: usize| -> bool {
        let moved = mover_rects[i];
        let destination = LogicalRect {
            origin: LogicalPosition {
                x: moved.origin.x + delta.0 - slack,
                y: moved.origin.y + delta.1 - slack,
            },
            size: LogicalSize {
                width: moved.size.width + 2.0 * slack,
                height: moved.size.height + 2.0 * slack,
            },
        };
        let reach = intersect_logical_rects(destination, mover_rects[j]);
        reach.size.width > 0.0 && reach.size.height > 0.0
    };
    // `owed[i]`: how many movers whose old rect the blit of `i` writes over are still to be
    // blitted; `clobbered_by[j]`: the movers whose blit writes over the old rect of `j`.
    let mut owed = vec![0_usize; count];
    let mut clobbered_by: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (i, owed_by_i) in owed.iter_mut().enumerate() {
        for (j, clobbering) in clobbered_by.iter_mut().enumerate() {
            if i != j && clobbers(i, j) {
                *owed_by_i += 1;
                clobbering.push(i);
            }
        }
    }
    let mut blitted = vec![false; count];
    let mut order = Vec::with_capacity(count);
    while order.len() < count {
        let Some(next) = (0..count)
            .find(|&i| !blitted[i] && owed[i] == 0)
            .or_else(|| (0..count).find(|&i| !blitted[i]))
        else {
            break;
        };
        blitted[next] = true;
        order.push(next);
        for &i in &clobbered_by[next] {
            owed[i] = owed[i].saturating_sub(1);
        }
    }
    order
}

/// ROUND 3 of the incremental present — the layout-translation blit. The
/// translated diff classified the dominant movers as MOVES (no damage);
/// shift their pixels here and repaint only the exceptions + exposed strips.
/// Sign map: the shifter takes SCROLL deltas (offset +d moves content by
/// −d), so a layout move BY +d passes delta −d anchored at offset (0,0).
///
/// Extracted from the dll headless present so BOTH backends (the shells'
/// `render_frame` and the e2e twin) execute the identical blit — before
/// this, the twin had no notion of a `TranslateHint` at all, so every
/// mover-blit bug was structurally untestable in the harness.
///
/// One blit PER MOVER RECT (never the union — the gaps between movers are
/// static backdrop that must not be dragged). Clip per mover =
/// old∪(old+delta) so both the vacated source and the destination lie
/// inside the memmove region; exposed strips repaint per mover, and so does
/// whatever is painted over a mover without moving with it, which the
/// memmove dragged ([`PaintedOverMovers`]). The blits run in the order
/// [`blit_order`] gives, so that none writes over the old pixels of a mover that
/// is still to be moved.
#[must_use]
pub fn execute_translate_blit(
    output: &mut AzulPixmap,
    hint: &TranslateHint,
    exceptions: &[LogicalRect],
    mover_rects: &[LogicalRect],
    rider_rects: &[LogicalRect],
    new_display_list: &DisplayList,
    dpi_factor: f32,
) -> TranslateBlitResult {
    execute_translate_blit_switched(
        output,
        hint,
        exceptions,
        mover_rects,
        rider_rects,
        new_display_list,
        dpi_factor,
        PaintSwitches::default(),
    )
}

/// [`execute_translate_blit`] under the knobs of a window (`switches`: its trace).
#[must_use]
pub fn execute_translate_blit_switched(
    output: &mut AzulPixmap,
    hint: &TranslateHint,
    exceptions: &[LogicalRect],
    mover_rects: &[LogicalRect],
    rider_rects: &[LogicalRect],
    new_display_list: &DisplayList,
    dpi_factor: f32,
    switches: PaintSwitches,
) -> TranslateBlitResult {
    let mut res = TranslateBlitResult::default();
    let d = hint.delta;
    // Where every mover now is: what lies inside one moved with it. A mover
    // that changed height while its content rode its top left counts whole:
    // the blit moved what both its boxes show, the vacated strip and the
    // diff repaint the rest.
    let destinations: Vec<LogicalRect> = mover_rects
        .iter()
        .map(|m| moved_by(*m, (-d.0, -d.1)))
        .chain(rider_rects.iter().copied())
        .collect();
    if switches.blit_debug {
        eprintln!(
            "[blit] delta={:?} movers={} exceptions={}",
            d,
            mover_rects.len(),
            exceptions.len()
        );
        for m in mover_rects {
            eprintln!("[blit]   mover {m:?}");
        }
        for e in exceptions {
            eprintln!("[blit]   exception {e:?}");
        }
    }
    // Read from the list ONCE for every mover (A1-44): each mover used to read the whole
    // list once per vacated strip for the text runs, and twice more for what is painted over
    // it, with every destination asked for every item - movers x items x (2 + movers).
    let text_boxes: Vec<LogicalRect> = if mover_rects.is_empty() {
        Vec::new()
    } else {
        new_display_list
            .items
            .iter()
            .filter(|item| matches!(item, DisplayListItem::Text { .. }))
            .filter_map(DisplayListItem::bounds)
            .map(|b| LogicalRect {
                origin: LogicalPosition {
                    x: b.origin.x - 1.0,
                    y: b.origin.y - 1.0,
                },
                size: LogicalSize {
                    width: b.size.width + 2.0,
                    height: b.size.height + 2.0,
                },
            })
            .collect()
    };
    let over_movers = if mover_rects.is_empty() {
        PaintedOverMovers::default()
    } else {
        PaintedOverMovers::of(new_display_list, &destinations)
    };
    for &mover in &blit_order(mover_rects, d, dpi_factor) {
        let mr = &mover_rects[mover];
        let dest = LogicalRect {
            origin: LogicalPosition {
                x: mr.origin.x + d.0,
                y: mr.origin.y + d.1,
            },
            size: mr.size,
        };
        let x0 = mr.origin.x.min(dest.origin.x);
        let y0 = mr.origin.y.min(dest.origin.y);
        let x1 = (mr.origin.x + mr.size.width).max(dest.origin.x + dest.size.width);
        let y1 = (mr.origin.y + mr.size.height).max(dest.origin.y + dest.size.height);
        let clip = LogicalRect {
            origin: LogicalPosition { x: x0, y: y0 },
            size: LogicalSize {
                width: x1 - x0,
                height: y1 - y0,
            },
        };
        let strips = scroll_shift_region_exact(output, &clip, (-d.0, -d.1), (0.0, 0.0), dpi_factor);
        let moved = !strips.is_empty();
        // Inflate the vacated strips by 1px: LCD fringe of a run hugging the
        // mover's edge hangs one device pixel OUTSIDE the mover rect, so the
        // un-inflated vacated region leaves that column stale after the move
        // (the full-repaint control clears it via the diff's own text
        // inflation — the gate diverged by exactly that column). A wider
        // strip that now cuts a destination run is already handled by the
        // fringe-touching-runs-damaged-whole rule below.
        let strips: Vec<LogicalRect> = strips
            .iter()
            .map(|r| LogicalRect {
                origin: LogicalPosition {
                    x: r.origin.x - 1.0,
                    y: r.origin.y - 1.0,
                },
                size: LogicalSize {
                    width: r.size.width + 2.0,
                    height: r.size.height + 2.0,
                },
            })
            .collect();
        res.damage.extend(strips.iter().copied());
        // LCD text is FIR-fringed: a run STARTING at the blit destination
        // hangs 1px of fringe INTO the vacated strip. A strip-clipped repaint
        // cannot reproduce that fringe (the colorimetric blend reads
        // neighbours), so any text run whose 1px-inflated bounds touch a
        // strip is damaged WHOLE — cleared and re-rendered exactly like the
        // full-repaint control.
        for strip in &strips {
            for inflated in &text_boxes {
                let ix = inflated.origin.x < strip.origin.x + strip.size.width
                    && strip.origin.x < inflated.origin.x + inflated.size.width
                    && inflated.origin.y < strip.origin.y + strip.size.height
                    && strip.origin.y < inflated.origin.y + inflated.size.height;
                if ix {
                    res.damage.push(*inflated);
                }
            }
        }
        // What is painted OVER a mover without moving with it: a scroll
        // container's bar (the viewport's tops the whole page), the focus
        // ring the engine inserts at the end of its frame. They belong to
        // the movers' ANCESTORS, which `compute_patch_move_summary` takes to
        // paint below them. The memmove dragged the part of them inside
        // `clip` by the move, and an unchanged item is in no diff's damage:
        // the old thumb or ring side stayed where the move put it. Repaint
        // that part where it is and where its pixels were dragged to. (The
        // hint is refused while anything is scrolled -
        // `translate_hint_for_patch` - so the list's bounds are where things
        // are painted.)
        if moved {
            for over in over_movers.over(new_display_list, &dest) {
                let under = intersect_logical_rects(over, clip);
                if under.size.width > 0.0 && under.size.height > 0.0 {
                    res.damage.push(under);
                    res.damage.push(intersect_logical_rects(
                        moved_by(under, (-d.0, -d.1)),
                        clip,
                    ));
                }
            }
        }
        res.present_extra.push(clip);
    }
    res.damage.extend(exceptions.iter().copied());
    if switches.blit_debug {
        eprintln!("[blit]   damage {:?}", res.damage);
    }
    res
}

/// If `it` draws a scrollbar, the bar's bounds (track and buttons).
fn scrollbar_bounds(it: &DisplayListItem) -> Option<LogicalRect> {
    match it {
        DisplayListItem::ScrollBarStyled { info } => Some(*info.bounds.inner()),
        DisplayListItem::ScrollBar { bounds, .. } => Some(*bounds.inner()),
        _ => None,
    }
}

/// The visual bounds of everything `display_list` paints OVER the mover now
/// at `dest` without moving with it:
///
/// - every scrollbar: a scroll container paints its bar after its content,
///   and the viewport's bar tops the whole page;
/// - every other painting item AFTER the mover's first item (the first one
///   inside `dest`) that lies inside no mover's destination - an ancestor's
///   focus ring, which the engine inserts at the end of its frame (the layer
///   of CSS 2.2 Appendix E step 10), or an ancestor's inline content, which
///   paints after its block children's backgrounds.
///
/// What lies inside a destination moved with its mover. What is painted
/// before the mover is below its opaque background (`compute_patch_move_
/// summary` blits only opaque movers). An item this finds that does not
/// cross the blit clip costs nothing: the caller intersects.
///
/// Read from the list in two steps: [`PaintedOverMovers::of`] once for all movers of a
/// frame, [`PaintedOverMovers::over`] per mover.
#[cfg(test)]
fn painted_over_mover(
    display_list: &DisplayList,
    dest: &LogicalRect,
    destinations: &[LogicalRect],
) -> Vec<LogicalRect> {
    PaintedOverMovers::of(display_list, destinations).over(display_list, dest)
}

/// Is `r` inside `outer`, to half a pixel?
fn inside_within_half_a_pixel(outer: &LogicalRect, r: &LogicalRect) -> bool {
    const EPS: f32 = 0.5;
    r.origin.x >= outer.origin.x - EPS
        && r.origin.y >= outer.origin.y - EPS
        && r.origin.x + r.size.width <= outer.origin.x + outer.size.width + EPS
        && r.origin.y + r.size.height <= outer.origin.y + outer.size.height + EPS
}

/// Does `it` paint (for [`PaintedOverMovers`]: no state item, no hit-test area)?
const fn paints_for_a_mover(it: &DisplayListItem) -> bool {
    !it.is_state_management() && !matches!(it, DisplayListItem::HitTestArea { .. })
}

/// What is painted over movers (the rule above `painted_over_mover`), the part that is the
/// same for every mover of a frame, in list order: every scrollbar (`is_bar`), and every other painting item whose
/// ink lies inside no destination. One mover then only needs the index of its first item.
#[derive(Debug, Default)]
struct PaintedOverMovers {
    /// (index in the list, bounds, is it a scrollbar).
    candidates: Vec<(usize, LogicalRect, bool)>,
}

impl PaintedOverMovers {
    fn of(display_list: &DisplayList, destinations: &[LogicalRect]) -> Self {
        let candidates = display_list
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, it)| {
                if let Some(bar) = scrollbar_bounds(it) {
                    return Some((i, bar, true));
                }
                if !paints_for_a_mover(it) {
                    return None;
                }
                // (A run's ink as the list knows it, A3-core-26.)
                let b = display_list.visual_bounds_of(i)?;
                (!destinations.iter().any(|m| inside_within_half_a_pixel(m, &b))).then_some((i, b, false))
            })
            .collect();
        Self { candidates }
    }

    /// What is painted over the mover now at `dest`: every scrollbar, and the other
    /// candidates after the mover's first item.
    fn over(&self, display_list: &DisplayList, dest: &LogicalRect) -> Vec<LogicalRect> {
        let first = display_list.items.iter().position(|it| {
            paints_for_a_mover(it) && it.bounds().is_some_and(|b| inside_within_half_a_pixel(dest, &b))
        });
        self.candidates
            .iter()
            .filter(|(i, _, is_bar)| *is_bar || first.is_some_and(|f| *i > f))
            .map(|(_, b, _)| *b)
            .collect()
    }
}

/// The reference frames (CSS transforms) open at a display-list item, as the
/// rasteriser draws through them: each a matrix about its frame's origin in
/// the coordinates of the frames around it. A damage rect found in item
/// coordinates is painted where these map it.
#[derive(Clone, Default)]
struct FrameStack {
    /// `(origin, matrix)`, outermost first; identity frames are kept (a Pop
    /// pops exactly one).
    frames: Vec<(LogicalPosition, azul_core::transform::ComputedTransform3D)>,
}

impl FrameStack {
    /// A `PushReferenceFrame`'s matrix about its origin, in the scrolled
    /// coordinates the items around it are damaged in.
    fn push(
        &mut self,
        origin: LogicalPosition,
        matrix: azul_core::transform::ComputedTransform3D,
    ) {
        self.frames.push((origin, matrix));
    }

    fn pop(&mut self) {
        self.frames.pop();
    }

    /// The summed translation of the open frames, when every one of them
    /// only moves what it paints; `None` when one turns, scales or tilts it.
    fn translation(&self) -> Option<(f32, f32)> {
        self.frames
            .iter()
            .try_fold((0.0_f32, 0.0_f32), |(x, y), (_, m)| {
                translation_2d(&m.m).map(|(tx, ty)| (x + tx, y + ty))
            })
    }

    /// Where `r` is painted, through every open frame from the innermost
    /// out; `None` for a matrix with perspective, whose image is no rect.
    /// The rect's corners go through all the frames before the box is taken
    /// around them: a box around a box around a turned rect grows with every
    /// frame (a spinner turned inside a turned frame damaged 58 px for its
    /// 32 px).
    ///
    /// A frame that is not the identity or a move is COMPOSITED: painted into a surface
    /// and resampled where it lands (`pixmap::blit_pixmap_affine_clipped`). A destination
    /// pixel takes a share of a surface pixel when its centre maps to within half a
    /// surface pixel of it, and the surface pixels that hold `r` are those of its device
    /// box (up to a pixel past `r`): what is painted reaches up to 1.5 device px past `r`
    /// in the frame's own space, mapped out with it. So before `r`'s corners go through
    /// such a frame they are moved out by [`COMPOSITE_REACH`] in the frame's space (every
    /// corner in all four diagonal directions: the hull of those is `r` grown, also when
    /// `r` came out of an inner frame as a slanted quad), and the box that comes out at
    /// the end is grown by [`DIRECT_REACH`], for the turned frames a view draws without a
    /// surface (an edge's anti-aliasing and a run's anchor, rounded to a whole pixel, are
    /// device pixels whatever the matrix's scale).
    ///
    /// The geometric image alone left that ring out of the damage: a box turned by 30
    /// degrees whose left tip is at x = 65.0 has a faint column 64; turned elsewhere by a
    /// value, its old place was repainted from x = 65 and the pixel (64, 138) stayed
    /// (`a2_cpu_the_damaged_render_is_the_full_render_over_random_pans_zooms_fades_and_
    /// edits`, seed 1, step 19).
    ///
    /// Example: `r` = (10, 10) 20 x 10 through `scale(3)` about (0, 0): the corners
    /// (10 - 2, 10 - 2) .. (30 + 2, 20 + 2) land at (24, 24) .. (96, 66), grown by 1:
    /// (23, 23) 74 x 44, where the image alone is (30, 30) 60 x 30.
    fn map(&self, r: LogicalRect) -> Option<LogicalRect> {
        if self.frames.is_empty() {
            return Some(r);
        }
        let mut corners = vec![
            (r.origin.x, r.origin.y),
            (r.origin.x + r.size.width, r.origin.y),
            (r.origin.x, r.origin.y + r.size.height),
            (r.origin.x + r.size.width, r.origin.y + r.size.height),
        ];
        let mut composited = false;
        for (origin, m) in self.frames.iter().rev() {
            let mm = &m.m;
            let affine = mm[0][2] == 0.0
                && mm[0][3] == 0.0
                && mm[1][2] == 0.0
                && mm[1][3] == 0.0
                && (mm[3][3] - 1.0).abs() < f32::EPSILON;
            if !affine {
                return None;
            }
            if translation_2d(mm).is_none() {
                composited = true;
                // (At most a few such frames are nested; past 256 points the box of the
                // points stands in for them.)
                if corners.len() > 256 {
                    let (x0, x1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.0), b.max(c.0)));
                    let (y0, y1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.1), b.max(c.1)));
                    corners = vec![(x0, y0), (x1, y0), (x0, y1), (x1, y1)];
                }
                corners = corners
                    .iter()
                    .flat_map(|(x, y)| {
                        [
                            (x - COMPOSITE_REACH, y - COMPOSITE_REACH),
                            (x + COMPOSITE_REACH, y - COMPOSITE_REACH),
                            (x - COMPOSITE_REACH, y + COMPOSITE_REACH),
                            (x + COMPOSITE_REACH, y + COMPOSITE_REACH),
                        ]
                    })
                    .collect();
            }
            for c in &mut corners {
                let (px, py) = (c.0 - origin.x, c.1 - origin.y);
                *c = (
                    px * mm[0][0] + py * mm[1][0] + mm[3][0] + origin.x,
                    px * mm[0][1] + py * mm[1][1] + mm[3][1] + origin.y,
                );
            }
        }
        let (x0, x1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.0), b.max(c.0)));
        let (y0, y1) = corners.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(c.1), b.max(c.1)));
        let out = if composited { DIRECT_REACH } else { 0.0 };
        Some(LogicalRect::new(
            LogicalPosition::new(x0 - out, y0 - out),
            LogicalSize::new(x1 - x0 + 2.0 * out, y1 - y0 + 2.0 * out),
        ))
    }

    /// [`Self::map`] for the HULL of what a frame paints (`FrameIndex::hull_with`): where
    /// its points are painted through every open frame from the innermost out, and the box
    /// around them at the end. `None` for a matrix with perspective, and for no points.
    ///
    /// The content of a frame whose own matrix changed goes through this, the frame's
    /// matrix pushed last: a box is taken ONCE, at the end. Through [`Self::map`] with the
    /// frame's extent - a box that already is a box around the turned frames inside it -
    /// the box was taken at every level, and a spinner's arc (three turning frames in each
    /// other, 32 px) was damaged 66 px wide per animation frame (`hull_with` has the
    /// numbers).
    ///
    /// The rule is `map`'s, point for point: before a composited frame every point is moved
    /// out by [`COMPOSITE_REACH`] in the four diagonal directions, the box at the end is
    /// grown by [`DIRECT_REACH`], and past 256 points the corners of their box stand in. A
    /// point's own reach (what the composited frames INSIDE the hull's frame paint around
    /// it) is stretched by each matrix it goes through (`hull_through`) and counted when the
    /// box is taken. For the four corners of a rect this is `map` of the rect, bit for bit.
    fn map_hull(&self, hull: &[crate::solver3::display_list::HullPoint]) -> Option<LogicalRect> {
        use crate::solver3::display_list::{hull_box, hull_of_rect, hull_through, HullPoint};

        let mut points: Vec<HullPoint> = hull.to_vec();
        let mut composited = false;
        for (origin, m) in self.frames.iter().rev() {
            if translation_2d(&m.m).is_none() {
                if points.len() > 256 {
                    points = hull_of_rect(hull_box(&points)?).to_vec();
                }
                points = points
                    .iter()
                    .flat_map(|(x, y, reach)| {
                        [
                            (x - COMPOSITE_REACH, y - COMPOSITE_REACH, *reach),
                            (x + COMPOSITE_REACH, y - COMPOSITE_REACH, *reach),
                            (x - COMPOSITE_REACH, y + COMPOSITE_REACH, *reach),
                            (x + COMPOSITE_REACH, y + COMPOSITE_REACH, *reach),
                        ]
                    })
                    .collect();
            }
            // (This frame's reach is the four points above: none is added to the radius.)
            composited |= hull_through(&mut points, *origin, &m.m, 0.0)?;
        }
        let around = hull_box(&points)?;
        let out = if composited { DIRECT_REACH } else { 0.0 };
        Some(LogicalRect::new(
            LogicalPosition::new(around.origin.x - out, around.origin.y - out),
            LogicalSize::new(around.size.width + 2.0 * out, around.size.height + 2.0 * out),
        ))
    }
}

/// How far past a rect what is painted of it reaches when the frame it is in is composited
/// (`FrameStack::map`), logical px in the frame's own space: 1.5 device px (a pixel of the
/// surface's device box past the rect, and half a surface pixel of the resampling), which
/// 2 logical px hold at every scale factor from 0.75 up.
const COMPOSITE_REACH: f32 = 2.0;

/// How far past the image of a rect a turned frame that is drawn without a surface can
/// paint, logical px where it lands (`FrameStack::map`).
const DIRECT_REACH: f32 = 1.0;

/// The live matrices of the animated reference frames (`TransformKey.id ->
/// matrix`, as `extract_gpu_values` reads them) in the frame before (`old`)
/// and in this one (`new`). A frame whose key has a live value is painted
/// with it, not with the matrix the list was built with: a change inside a
/// sliding toast card is damaged where the card is now, not where it
/// started. Empty maps mean "the lists' own matrices".
///
/// It also carries the knobs of the diff (`PaintSwitches`, the window's `RenderSettings::paint`):
/// the damage refinements (skip the items that paint nothing, the strips of a resized rect:
/// default ON; they were landed default-OFF because honest, smaller, damage un-masked what
/// looked like a cross-path LCD divergence, the real defect was twofold and is FIXED: the FIR
/// spread of the LCD pixfmts wrote two stripes outside the renderer clip, double-blending
/// retained fringe on damage-rect repaints, and a changed Text item's damage did not cover the
/// 1-device-px fringe overhang; the corpus damage-soundness gate is green with the refinements
/// on, and `AZ_DL_DIFF_REFINE=0` remains as the kill switch), and the trace of the diff.
#[derive(Clone, Copy, Debug, Default)]
pub struct FrameValues<'a> {
    pub old: Option<&'a HashMap<usize, azul_core::transform::ComputedTransform3D>>,
    pub new: Option<&'a HashMap<usize, azul_core::transform::ComputedTransform3D>>,
    /// The knobs of the diff; the default is the shipping paths and no trace.
    pub switches: PaintSwitches,
    /// The size of the frame the damage is for, logical px. What lies past it is no damage
    /// and is cut BEFORE the rects are merged: a window that shrinks damages the old bounds
    /// of the boxes it narrowed, and merged first, the L those pieces make became the whole
    /// old window, which the cut then left as the whole new one. `None`: no cut (the lists
    /// of a view, whose coordinates are the view's own).
    pub frame: Option<LogicalSize>,
}

impl FrameValues<'_> {
    fn old_matrix(
        &self,
        key: usize,
        built: azul_core::transform::ComputedTransform3D,
    ) -> azul_core::transform::ComputedTransform3D {
        self.old.and_then(|m| m.get(&key)).copied().unwrap_or(built)
    }

    fn new_matrix(
        &self,
        key: usize,
        built: azul_core::transform::ComputedTransform3D,
    ) -> azul_core::transform::ComputedTransform3D {
        self.new.and_then(|m| m.get(&key)).copied().unwrap_or(built)
    }
}

/// Whether a reference frame of either list paints where a blit by `hint` reads or writes: the
/// moved region where it was and where the delta puts it. The blit memmoves pixels of the window
/// there, so what the frame paints inside the region is dragged along (or written over) without
/// the layout having moved it. A frame no box can bound (a matrix with perspective) counts.
///
/// Only the frames that are not inside another are asked: their extent has the ones inside.
fn reference_frame_in_the_way(
    old: &DisplayList,
    new: &DisplayList,
    hint: &TranslateHint,
    values: FrameValues<'_>,
) -> bool {
    let region = union_rects(hint.region_old, moved_by(hint.region_old, (-hint.delta.0, -hint.delta.1)));
    let built_only = HashMap::new();
    let reaches = |list: &DisplayList,
                   live: Option<&HashMap<usize, azul_core::transform::ComputedTransform3D>>,
                   matrix: &dyn Fn(usize, azul_core::transform::ComputedTransform3D)
                       -> azul_core::transform::ComputedTransform3D| {
        let mut depth = 0_usize;
        for (idx, item) in list.items.iter().enumerate() {
            match item {
                DisplayListItem::PushReferenceFrame { transform_key, bounds, initial_transform } => {
                    depth += 1;
                    if depth > 1 {
                        continue;
                    }
                    let Some(extent) = list
                        .frame_index()
                        .extent_with(&list.items, idx, live.unwrap_or(&built_only))
                    else {
                        return true;
                    };
                    let mut frame = FrameStack::default();
                    frame.push(bounds.inner().origin, matrix(transform_key.id, *initial_transform));
                    let Some(painted) = frame.map(extent) else {
                        return true;
                    };
                    let shared = intersect_logical_rects(painted, region);
                    if shared.size.width > 0.0 && shared.size.height > 0.0 {
                        return true;
                    }
                }
                DisplayListItem::PopReferenceFrame => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        false
    };
    reaches(old, values.old, &|key, built| values.old_matrix(key, built))
        || reaches(new, values.new, &|key, built| values.new_matrix(key, built))
}

/// Whether a clip that did not move with the content cuts the pixels a blit by `hint` moves: it
/// crosses the region, where the pixels are and where the delta puts them, and does not hold it.
/// The blit moves the pixels of the window whatever clips them, so what the clip hid is dragged
/// in and what it showed is dragged out of it (a box of 200 px in a clip of 100 px that moved up
/// by 50 px: the blit moved 50 px of the page above the clip).
fn clip_in_the_way(old: &DisplayList, new: &DisplayList, hint: &TranslateHint) -> bool {
    let region = union_rects(hint.region_old, moved_by(hint.region_old, (-hint.delta.0, -hint.delta.1)));
    let cuts = |clip: LogicalRect| {
        let shared = intersect_logical_rects(clip, region);
        let touches = shared.size.width > 0.0 && shared.size.height > 0.0;
        let holds = clip.origin.x <= region.origin.x
            && clip.origin.y <= region.origin.y
            && clip.origin.x + clip.size.width >= region.origin.x + region.size.width
            && clip.origin.y + clip.size.height >= region.origin.y + region.size.height;
        touches && !holds
    };
    old.items.iter().zip(new.items.iter()).any(|(o, n)| match (o, n) {
        (DisplayListItem::PushClip { bounds: ob, .. }, DisplayListItem::PushClip { bounds: nb, .. }) => {
            !items_equal_translated(o, n, hint.delta) && (cuts(ob.0) || cuts(nb.0))
        }
        (DisplayListItem::PushClip { bounds, .. }, _) | (_, DisplayListItem::PushClip { bounds, .. }) => {
            cuts(bounds.0)
        }
        _ => false,
    })
}

/// Cuts the damage to the frame it is for, before it is merged ([`FrameValues::frame`]).
fn cut_to_the_frame(damage: &mut Vec<LogicalRect>, values: FrameValues<'_>) {
    if let Some(frame) = values.frame {
        clip_damage_to_frame(damage, frame.width, frame.height);
    }
}

/// The diff gives up: no rect can say what changed, and the frame is repainted whole. `AZ_BLIT_DEBUG`
/// prints why, because the full repaint is the one answer that carries no trace of its cause.
fn diff_bailed<T>(values: FrameValues<'_>, reason: &str) -> Option<T> {
    if values.switches.blit_debug {
        eprintln!("[dldiff] full repaint: {reason}");
    }
    None
}

/// What one item of a changed window is, once the window of the other list was matched against it
/// ([`match_the_window`]).
#[derive(Debug, Clone, PartialEq)]
enum WindowItem {
    /// Painted the same way in the other list, in the same place and the same context: no pixel
    /// of it changed.
    Matched,
    /// No partner: damaged by what it paints.
    Own,
    /// A flat fill whose partner in the other window has the same colour: damaged by these
    /// pieces only, what one of the two covers and the other does not (window coordinates).
    Pieces(Vec<LogicalRect>),
}

/// The longest changed window ([`match_the_window`]) that is matched item by item.
const MATCHED_WINDOW_LIMIT: usize = 50_000;

/// How far ahead in the other window an item looks for its partner.
const MATCH_LOOKAHEAD: usize = 256;

/// How far ahead in the other window a flat fill looks for a fill of its colour.
const FILL_LOOKAHEAD: usize = 16;

/// What an item of a list is, where it is painted: its place in the contexts around it, and a
/// signature that two equal items painted the same way share ([`match_the_window`]).
struct ItemKey {
    /// The context node of the item; `None` for one that is not matched: a push or a pop, one
    /// that is not drawn from its own values, one inside a frame that moved.
    context: Option<u32>,
    /// What two items that paint the same pixels share.
    sig: u64,
    /// The part of the item that shows: its bounds in the window, cut to the clips around it and
    /// to the frame (a rounded clip or a reference frame is in the context, not here).
    region: Option<LogicalRect>,
    /// The offset of the scroll frames the item is in.
    scroll: (f32, f32),
}

/// A scope open in a walk of [`match_the_window`].
#[derive(Clone, Copy)]
struct OpenScope {
    node: u32,
    /// A reference frame whose matrix is not the same in both frames.
    moved: bool,
    is_frame: bool,
    /// The scroll offsets of the frames open, summed.
    scroll: (f32, f32),
    /// The square clips open, as the window shows them, cut to one rect.
    clip: Option<LogicalRect>,
}

/// Match the items of the changed windows of two lists, old and new, one to one and in order.
///
/// The damage of a window used to be every item in it, both lists: a form that grew one field
/// damaged all its fields, a window that shrank damaged the whole of what it still shows. A pair
/// of items that are visually equal, are drawn in the same context (the same rounded clips,
/// stacking contexts and reference frames, whose matrices are the same in both frames) and show
/// the same part of themselves at the same place paints the same pixels in both lists. A square
/// clip and a scroll frame are no context: the clip only cuts the part of the item that shows, and
/// the frame only moves it, and a scroll bar that came with the clip of a page, or a page clip
/// that is the window in both lists, changes nothing of what is inside. Pairs in one order in
/// both lists compose in one order, so a pixel that no unmatched item covers is the same in both
/// frames. What is left unmatched is damaged as before.
///
/// Two unmatched flat fills of one colour between the same two pairs lie in the same place in the
/// order: only what one of them shows and the other does not changes (the page behind a window
/// that shrank is such a pair).
///
/// `None` (no matching, the whole window is damaged) when a window is too long, or a list holds a
/// filter, which reads the pixels around the items under it.
fn match_the_window(
    old: &DisplayList,
    new: &DisplayList,
    prefix: usize,
    suffix: usize,
    values: FrameValues<'_>,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
) -> Option<(Vec<WindowItem>, Vec<WindowItem>, Vec<Option<usize>>)> {
    use crate::solver3::display_list::scope_of;
    use std::hash::{Hash, Hasher};

    let (o, n) = (&old.items, &new.items);
    let (wo, wn) = (o.len() - suffix - prefix, n.len() - suffix - prefix);
    if wo.max(wn) > MATCHED_WINDOW_LIMIT {
        return None;
    }
    let reads_around = |items: &[DisplayListItem]| {
        items.iter().any(|item| {
            matches!(
                item,
                DisplayListItem::PushFilter { .. } | DisplayListItem::PushBackdropFilter { .. }
            )
        })
    };
    if reads_around(o) || reads_around(n) {
        return None;
    }
    // A frame whose matrix is not the same in both frames paints what is inside it in another
    // place in each.
    let moved_frame = |item: &DisplayListItem| match item {
        DisplayListItem::PushReferenceFrame { transform_key, initial_transform, .. } => {
            values.old_matrix(transform_key.id, *initial_transform)
                != values.new_matrix(transform_key.id, *initial_transform)
        }
        _ => false,
    };
    // The frame both lists are compared in: what lies past it is not on the screen.
    let frame = values.frame.map(|size| LogicalRect {
        origin: LogicalPosition { x: 0.0, y: 0.0 },
        size,
    });
    let shifted = |r: LogicalRect, by: (f32, f32)| LogicalRect {
        origin: LogicalPosition { x: r.origin.x - by.0, y: r.origin.y - by.1 },
        size: r.size,
    };

    // The contexts: a tree whose nodes are the pushes (of the old list; those of the new list that
    // are visually equal to one of them share its node), and whose path to the root is what is
    // open around an item. `children[node]` = (index of the old push, the child's node, claimed).
    let mut children: Vec<Vec<(usize, u32, bool)>> = vec![Vec::new()];

    // One walk of a list from its first item to the end of its window: the keys of the items of
    // the window. What comes before the window is walked too, for the scopes it leaves open.
    let mut walk = |list: &DisplayList,
                    end: usize,
                    window_start: usize,
                    is_old: bool,
                    offsets: &ScrollOffsetMap|
     -> Vec<ItemKey> {
        let items = &list.items;
        let mut out = Vec::with_capacity(end - window_start);
        let base = OpenScope {
            node: 0,
            moved: false,
            is_frame: false,
            scroll: (0.0, 0.0),
            clip: None,
        };
        let mut open = vec![base];
        let mut moved_open = 0_usize;
        let mut frames_open = 0_usize;
        for (at, item) in items.iter().enumerate().take(end) {
            let top = open.last().copied().unwrap_or(base);
            let mut context = None;
            let mut scope = None;
            match item {
                // Only what shows of an item, and only where the frame puts it.
                DisplayListItem::PushClip { bounds, border_radius } if border_radius.is_zero() => {
                    let rect = shifted(*bounds.inner(), top.scroll);
                    let clip = top.clip.map_or(rect, |c| intersect_logical_rects(c, rect));
                    scope = Some(OpenScope { clip: Some(clip), ..top });
                }
                DisplayListItem::PushScrollFrame { scroll_id, .. } => {
                    let by = offsets.get(scroll_id).copied().unwrap_or((0.0, 0.0));
                    scope = Some(OpenScope {
                        scroll: (top.scroll.0 + by.0, top.scroll.1 + by.1),
                        ..top
                    });
                }
                DisplayListItem::PushStackingContext { .. } => scope = Some(top),
                _ => match scope_of(item) {
                    Some((_, true)) => {
                        let moved = moved_frame(item);
                        let shared = if is_old {
                            None
                        } else {
                            children[top.node as usize].iter().position(|&(old_at, _, claimed)| {
                                !claimed
                                    && o[old_at].is_visually_equal(item)
                                    && moved_frame(&o[old_at]) == moved
                            })
                        };
                        let node = if let Some(k) = shared {
                            children[top.node as usize][k].2 = true;
                            children[top.node as usize][k].1
                        } else {
                            let node = children.len() as u32;
                            children.push(Vec::new());
                            if is_old {
                                children[top.node as usize].push((at, node, false));
                            }
                            node
                        };
                        let clip = match item {
                            DisplayListItem::PushClip { bounds, .. } => {
                                let rect = shifted(*bounds.inner(), top.scroll);
                                Some(top.clip.map_or(rect, |c| intersect_logical_rects(c, rect)))
                            }
                            _ => top.clip,
                        };
                        scope = Some(OpenScope {
                            node,
                            moved,
                            is_frame: matches!(item, DisplayListItem::PushReferenceFrame { .. }),
                            clip,
                            ..top
                        });
                    }
                    Some((_, false)) => {
                        if open.len() > 1 {
                            if let Some(closed) = open.pop() {
                                moved_open -= usize::from(closed.moved);
                                frames_open -= usize::from(closed.is_frame);
                            }
                        }
                    }
                    None => {
                        let drawn_from_itself = !matches!(
                            item,
                            DisplayListItem::VirtualViewPlaceholder { .. }
                                | DisplayListItem::WebView { .. }
                                | DisplayListItem::HitTestArea { .. }
                                | DisplayListItem::TextLayout { .. }
                        );
                        if drawn_from_itself && moved_open == 0 {
                            context = Some(top.node);
                        }
                    }
                },
            }
            if let Some(scope) = scope {
                moved_open += usize::from(scope.moved);
                frames_open += usize::from(scope.is_frame);
                open.push(scope);
            }
            if at < window_start {
                continue;
            }
            // What shows of the item, and where.
            let region = list.visual_bounds_of(at).map(|visual| {
                let mut shown = shifted(visual, top.scroll);
                if let Some(clip) = top.clip {
                    shown = intersect_logical_rects(shown, clip);
                }
                if frames_open == 0 {
                    if let Some(frame) = frame {
                        shown = intersect_logical_rects(shown, frame);
                    }
                }
                shown
            });
            let bits = |v: f32| (v + 0.0).to_bits();
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            core::mem::discriminant(item).hash(&mut hasher);
            if let Some(b) = item.bounds() {
                for v in [b.origin.x, b.origin.y, b.size.width, b.size.height] {
                    bits(v).hash(&mut hasher);
                }
            }
            for v in <[f32; 2]>::from(top.scroll) {
                bits(v).hash(&mut hasher);
            }
            if let Some(r) = region {
                for v in [r.origin.x, r.origin.y, r.size.width, r.size.height] {
                    bits(v).hash(&mut hasher);
                }
            }
            out.push(ItemKey { context, sig: hasher.finish(), region, scroll: top.scroll });
        }
        out
    };
    let old_keys = walk(old, o.len() - suffix, prefix, true, old_offsets);
    let new_keys = walk(new, n.len() - suffix, prefix, false, new_offsets);

    // One to one and in order: each old item takes the next equal one of the new window within
    // reach (greedy, so that what is skipped over is damaged and nothing is paired twice).
    let mut partner: Vec<Option<usize>> = vec![None; wo];
    let mut taken = vec![false; wn];
    let mut cursor = 0;
    for (i, key) in old_keys.iter().enumerate() {
        let Some(context) = key.context else { continue };
        let end = (cursor + MATCH_LOOKAHEAD).min(wn);
        for j in cursor..end {
            if new_keys[j].context == Some(context)
                && new_keys[j].sig == key.sig
                && o[prefix + i].is_visually_equal(&n[prefix + j])
            {
                partner[i] = Some(j);
                taken[j] = true;
                cursor = j + 1;
                break;
            }
        }
    }

    // The flat fills left over between two matched pairs.
    let mut old_items: Vec<WindowItem> = (0..wo)
        .map(|i| if partner[i].is_some() { WindowItem::Matched } else { WindowItem::Own })
        .collect();
    let mut new_items: Vec<WindowItem> = (0..wn)
        .map(|j| if taken[j] { WindowItem::Matched } else { WindowItem::Own })
        .collect();
    let square_fill = |item: &DisplayListItem| match item {
        DisplayListItem::Rect { color, border_radius, .. } if border_radius.is_zero() => Some(*color),
        _ => None,
    };
    let (mut after_old, mut after_new) = (0, 0);
    let boundaries = partner
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.map(|j| (i, j)))
        .chain(core::iter::once((wo, wn)));
    for (i_end, j_end) in boundaries {
        let mut from = after_new;
        for i in after_old..i_end {
            // A scroll bar whose thumb alone changed lies in the same place in the order as the
            // one it was: only what the two thumbs do not share changes.
            if let (DisplayListItem::ScrollBarStyled { info: old_info }, Some(context)) =
                (&o[prefix + i], old_keys[i].context)
            {
                let end = (from + FILL_LOOKAHEAD).min(j_end);
                for j in from..end {
                    let DisplayListItem::ScrollBarStyled { info: new_info } = &n[prefix + j] else {
                        continue;
                    };
                    if new_items[j] != WindowItem::Own || new_keys[j].context != Some(context) {
                        continue;
                    }
                    let Some(mut pieces) =
                        thumb_difference(old_info, new_info, values, old_keys[i].scroll, new_keys[j].scroll)
                    else {
                        continue;
                    };
                    // As the old list's own coordinates, like the pieces of a fill.
                    for piece in &mut pieces {
                        piece.origin.x += old_keys[i].scroll.0;
                        piece.origin.y += old_keys[i].scroll.1;
                    }
                    old_items[i] = WindowItem::Pieces(pieces);
                    new_items[j] = WindowItem::Matched;
                    from = j + 1;
                    break;
                }
                continue;
            }
            let (Some(context), Some(shown_old), Some(oc)) =
                (old_keys[i].context, old_keys[i].region, square_fill(&o[prefix + i]))
            else {
                continue;
            };
            let end = (from + FILL_LOOKAHEAD).min(j_end);
            for j in from..end {
                let (Some(new_context), Some(shown_new), Some(nc)) =
                    (new_keys[j].context, new_keys[j].region, square_fill(&n[prefix + j]))
                else {
                    continue;
                };
                if new_items[j] != WindowItem::Own || new_context != context || nc != oc {
                    continue;
                }
                // What one shows and the other does not, in the coordinates of the old list.
                let by = old_keys[i].scroll;
                let mut pieces = rect_minus(shown_old, shown_new);
                pieces.extend(rect_minus(shown_new, shown_old));
                for piece in &mut pieces {
                    piece.origin.x += by.0;
                    piece.origin.y += by.1;
                }
                old_items[i] = WindowItem::Pieces(pieces);
                new_items[j] = WindowItem::Matched;
                from = j + 1;
                break;
            }
        }
        after_old = i_end + 1;
        after_new = j_end + 1;
    }
    if values.switches.blit_debug {
        let matched = partner.iter().filter(|p| p.is_some()).count();
        let paired = old_items.iter().filter(|i| matches!(i, WindowItem::Pieces(_))).count();
        eprintln!(
            "[dldiff] window old {wo} new {wn}: {matched} matched, {paired} fills paired"
        );
        if wo.max(wn) <= 200 {
            let text = |items: &[DisplayListItem], handled: &[WindowItem]| {
                items
                    .iter()
                    .zip(handled)
                    .map(|(item, how)| {
                        let how = match how {
                            WindowItem::Matched => "same",
                            WindowItem::Own => "OWN ",
                            WindowItem::Pieces(_) => "pcs ",
                        };
                        let item = format!("{item:?}").chars().take(170).collect::<String>();
                        format!("{how} {item}")
                    })
                    .collect::<Vec<_>>()
                    .join("\n    ")
            };
            eprintln!(
                "[dldiff]   old window:\n    {}",
                text(&o[prefix..prefix + wo], &old_items)
            );
            eprintln!(
                "[dldiff]   new window:\n    {}",
                text(&n[prefix..prefix + wn], &new_items)
            );
        }
    }
    Some((old_items, new_items, partner))
}

/// What an item of a changed window paints, as [`pixel_model_damage`] reads it.
// The number of an item is the one wide variant, and a fill is a colour: the enum is private, and
// a handful of ops of it are alive at a time.
#[allow(variant_size_differences)]
#[derive(Debug, Clone, PartialEq)]
enum PixelPaint {
    /// A square fill of one opaque colour: what was under it in its region is gone.
    Cover(ColorU),
    /// A square fill that lets what is under it show.
    Over(ColorU),
    /// Anything else that paints. Two ops of one number are the same item in both lists (an
    /// item and its partner); an item that has no partner has a number of its own.
    Item(u64),
}

/// One item of a changed window, where it shows.
#[derive(Debug, Clone)]
struct PixelOp {
    region: LogicalRect,
    paint: PixelPaint,
}

/// The most items of one window the pixel model looks at, and the most cells it tells apart.
const PIXEL_MODEL_MAX_OPS: usize = 256;
const PIXEL_MODEL_MAX_CELLS: usize = 20_000;
/// The most rects of candidate damage the model is asked about.
const PIXEL_MODEL_MAX_CANDIDATES: usize = 1024;

/// What the items of `list` up to the end of its changed window `window` paint near the `candidates`,
/// in the order they are painted, where they show in the frame: cut to the clips and the scroll
/// frames around them, moved by the scroll frames and the reference frames that only translate.
/// `None` when something the model does not read is open or in the list: a rounded clip, a mask,
/// an opacity or a filter, a frame that is more than a translation, a view of another list.
///
/// A scope that the window opens and does not close holds items after the window. They are the
/// same items in both lists and are painted where the scope puts them, so they are read up to the
/// item that closes the last of those scopes.
///
/// An item before the window is the same item in both lists and has the number `at << 2 | 2` in
/// both. An item after it has the number `SUFFIX_ITEM | distance from the end << 2` in both.
/// `pair_of[i]` is the number of the partner of the window's item `i` (an item the other
/// list has the same of, where it is); an item without one gets a number of its own, `own_tag`
/// apart from the other list's.
fn pixel_ops(
    list: &DisplayList,
    window: core::ops::Range<usize>,
    offsets: &ScrollOffsetMap,
    matrix_of: &dyn Fn(usize, azul_core::transform::ComputedTransform3D) -> azul_core::transform::ComputedTransform3D,
    pair_of: &[Option<u64>],
    own_tag: u64,
    frame: Option<LogicalRect>,
    candidates: &[LogicalRect],
) -> Option<Vec<PixelOp>> {
    #[derive(Clone, Copy)]
    struct Scope {
        scroll: (f32, f32),
        clip: Option<LogicalRect>,
        /// Opened by an item of the window.
        in_window: bool,
    }
    /// The flag that no other number of an item has.
    const SUFFIX_ITEM: u64 = 1 << 62;
    let shifted = |r: LogicalRect, by: (f32, f32)| LogicalRect {
        origin: LogicalPosition { x: r.origin.x - by.0, y: r.origin.y - by.1 },
        size: r.size,
    };
    let cut = |r: LogicalRect, clip: Option<LogicalRect>| clip.map_or(r, |c| intersect_logical_rects(r, c));
    let mut open = vec![Scope { scroll: (0.0, 0.0), clip: None, in_window: false }];
    let mut ops = Vec::new();
    for (at, item) in list.items.iter().enumerate() {
        if at >= window.end && !open.iter().any(|scope| scope.in_window) {
            break;
        }
        let in_window = window.contains(&at);
        let top = *open.last()?;
        match item {
            DisplayListItem::PushClip { bounds, border_radius } => {
                if !border_radius.is_zero() {
                    return None;
                }
                let clip = cut(shifted(*bounds.inner(), top.scroll), top.clip);
                open.push(Scope { clip: Some(clip), in_window, ..top });
                continue;
            }
            DisplayListItem::PushScrollFrame { clip_bounds, scroll_id, .. } => {
                let clip = cut(shifted(*clip_bounds.inner(), top.scroll), top.clip);
                let by = offsets.get(scroll_id).copied().unwrap_or((0.0, 0.0));
                open.push(Scope {
                    scroll: (top.scroll.0 + by.0, top.scroll.1 + by.1),
                    clip: Some(clip),
                    in_window,
                });
                continue;
            }
            DisplayListItem::PushReferenceFrame { transform_key, initial_transform, .. } => {
                let m = matrix_of(transform_key.id, *initial_transform);
                if !is_a_translation(&m.m) {
                    return None;
                }
                // The frame draws what is inside it moved by (tx, ty): the content is shown as
                // if the page had scrolled by the negative of it.
                open.push(Scope {
                    scroll: (top.scroll.0 - m.m[3][0], top.scroll.1 - m.m[3][1]),
                    in_window,
                    ..top
                });
                continue;
            }
            DisplayListItem::PushStackingContext { .. } => {
                open.push(Scope { in_window, ..top });
                continue;
            }
            DisplayListItem::PopClip
            | DisplayListItem::PopScrollFrame
            | DisplayListItem::PopReferenceFrame
            | DisplayListItem::PopStackingContext => {
                if open.len() > 1 {
                    open.pop();
                }
                continue;
            }
            DisplayListItem::PushOpacity { .. }
            | DisplayListItem::PushFilter { .. }
            | DisplayListItem::PushBackdropFilter { .. }
            | DisplayListItem::PushImageMaskClip { .. }
            | DisplayListItem::PushTextShadow { .. }
            | DisplayListItem::VirtualViewPlaceholder { .. }
            | DisplayListItem::WebView { .. } => return None,
            // A view that is the same in both lists shows what its own list says, which is
            // damaged by [`compute_virtual_view_damage`]; one that is not is of another list.
            DisplayListItem::VirtualView { .. }
                if in_window && pair_of.get(at - window.start).copied().flatten().is_none() =>
            {
                return None;
            }
            DisplayListItem::HitTestArea { .. } | DisplayListItem::TextLayout { .. } => continue,
            _ => {}
        }
        let Some(visual) = list.visual_bounds_of(at) else { continue };
        let mut shown = cut(shifted(visual, top.scroll), top.clip);
        if let Some(frame) = frame {
            shown = intersect_logical_rects(shown, frame);
        }
        if !(shown.size.width > 0.0 && shown.size.height > 0.0) {
            continue;
        }
        // What lies beside the places that are asked about does not paint in them. Each place is
        // taken for itself: the box around two of them, one of which lies far away (a run pushed
        // out of the window), has edges that a single-precision sum cannot tell apart.
        let near = candidates.iter().any(|candidate| {
            let reach = intersect_logical_rects(
                shown,
                LogicalRect {
                    origin: LogicalPosition { x: candidate.origin.x - 2.0, y: candidate.origin.y - 2.0 },
                    size: LogicalSize { width: candidate.size.width + 4.0, height: candidate.size.height + 4.0 },
                },
            );
            reach.size.width > 0.0 && reach.size.height > 0.0
        });
        if !near {
            continue;
        }
        let paint = match item {
            DisplayListItem::Rect { color, border_radius, .. }
                if border_radius.is_zero() && list.color_binding(at).is_none() =>
            {
                match color.a {
                    0 => continue,
                    255 => PixelPaint::Cover(*color),
                    _ => PixelPaint::Over(*color),
                }
            }
            _ => {
                // The fringe of anti-aliased ink is a pixel outside the region it is bounded by.
                shown = LogicalRect {
                    origin: LogicalPosition { x: shown.origin.x - 1.0, y: shown.origin.y - 1.0 },
                    size: LogicalSize { width: shown.size.width + 2.0, height: shown.size.height + 2.0 },
                };
                let id = if at < window.start {
                    ((at as u64) << 2) | 2
                } else if at >= window.end {
                    SUFFIX_ITEM | (((list.items.len() - at) as u64) << 2)
                } else {
                    pair_of
                        .get(at - window.start)
                        .copied()
                        .flatten()
                        .unwrap_or((((at - window.start) as u64) << 2) | own_tag)
                };
                PixelPaint::Item(id)
            }
        };
        ops.push(PixelOp { region: shown, paint });
        if ops.len() > PIXEL_MODEL_MAX_OPS {
            return None;
        }
    }
    Some(ops)
}

/// The paints that make up the pixels of the point `at`: what covers it, from the last opaque
/// fill on.
fn pixel_stack(ops: &[PixelOp], at: (f32, f32)) -> Vec<&PixelPaint> {
    let mut stack = Vec::new();
    for op in ops {
        let region = op.region;
        if at.0 >= region.origin.x
            && at.0 < region.origin.x + region.size.width
            && at.1 >= region.origin.y
            && at.1 < region.origin.y + region.size.height
        {
            if matches!(op.paint, PixelPaint::Cover(_)) {
                stack.clear();
            }
            stack.push(&op.paint);
        }
    }
    stack
}

/// What of `candidates` (what the items of two changed windows damage, by their bounds) is painted
/// by another stack of paints in the new window than in the old.
///
/// A pixel is what its items paint, in order, from the last opaque fill that covers it: two lists
/// in which the items over a point are the same ones, the fills the same colours, paint the same
/// pixel there however the items between them were cut, moved or numbered. A page that shrank
/// repaints its white background in a size of its own and a scroll frame of its own, over the
/// same white and under the same items: nothing changed but what lies where only one of the lists
/// has an item. The plane is cut at the edges of every item into cells, and a cell that no
/// candidate touches is not looked at.
///
/// `None` when there are too many items or too many cells to tell them apart.
fn pixel_model_damage(
    candidates: &[LogicalRect],
    old_ops: &[PixelOp],
    new_ops: &[PixelOp],
) -> Option<Vec<LogicalRect>> {
    if candidates.len() > PIXEL_MODEL_MAX_CANDIDATES {
        return None;
    }
    // The edges of the box around the candidates are the extreme edges of the candidates: the box
    // of a union that holds a candidate far away has an edge a single-precision sum cannot tell
    // from the origin, and cuts off the candidates that lie near.
    let mut bounds: Option<(f32, f32, f32, f32)> = None;
    for candidate in candidates {
        let edges = (
            candidate.origin.x,
            candidate.origin.y,
            candidate.origin.x + candidate.size.width,
            candidate.origin.y + candidate.size.height,
        );
        bounds = Some(bounds.map_or(edges, |b| (b.0.min(edges.0), b.1.min(edges.1), b.2.max(edges.2), b.3.max(edges.3))));
    }
    let (bx0, by0, bx1, by1) = bounds?;
    if !(bx0.is_finite() && by0.is_finite() && bx1.is_finite() && by1.is_finite()) {
        return None;
    }
    let mut xs = vec![bx0, bx1];
    let mut ys = vec![by0, by1];
    for region in candidates.iter().chain(old_ops.iter().chain(new_ops.iter()).map(|op| &op.region)) {
        for edge in [region.origin.x, region.origin.x + region.size.width] {
            if edge > bx0 && edge < bx1 {
                xs.push(edge);
            }
        }
        for edge in [region.origin.y, region.origin.y + region.size.height] {
            if edge > by0 && edge < by1 {
                ys.push(edge);
            }
        }
    }
    xs.sort_by(f32::total_cmp);
    ys.sort_by(f32::total_cmp);
    xs.dedup();
    ys.dedup();
    // A box of no width or no height has no cells: no claim is made about it.
    if xs.len() < 2 || ys.len() < 2 || (xs.len() - 1).saturating_mul(ys.len() - 1) > PIXEL_MODEL_MAX_CELLS {
        return None;
    }
    let touches = |cell: &LogicalRect, candidate: &LogicalRect| {
        cell.origin.x < candidate.origin.x + candidate.size.width
            && candidate.origin.x < cell.origin.x + cell.size.width
            && cell.origin.y < candidate.origin.y + candidate.size.height
            && candidate.origin.y < cell.origin.y + cell.size.height
    };
    let mut changed = Vec::new();
    for row in ys.windows(2) {
        // The cells of a row that differ one after the other are one rect.
        let mut run: Option<(f32, f32)> = None;
        for column in xs.windows(2) {
            let cell = LogicalRect {
                origin: LogicalPosition { x: column[0], y: row[0] },
                size: LogicalSize { width: column[1] - column[0], height: row[1] - row[0] },
            };
            let differs = candidates.iter().any(|candidate| touches(&cell, candidate)) && {
                let at = (column[0] + 0.5 * cell.size.width, row[0] + 0.5 * cell.size.height);
                pixel_stack(old_ops, at) != pixel_stack(new_ops, at)
            };
            match (differs, run) {
                (true, None) => run = Some((column[0], column[1])),
                (true, Some((from, _))) => run = Some((from, column[1])),
                (false, Some((from, to))) => {
                    changed.push(LogicalRect {
                        origin: LogicalPosition { x: from, y: row[0] },
                        size: LogicalSize { width: to - from, height: row[1] - row[0] },
                    });
                    run = None;
                }
                (false, None) => {}
            }
        }
        if let Some((from, to)) = run {
            changed.push(LogicalRect {
                origin: LogicalPosition { x: from, y: row[0] },
                size: LogicalSize { width: to - from, height: row[1] - row[0] },
            });
        }
    }
    Some(changed)
}

/// Opens a clip of `bounds` (as the items around it are placed, under the scroll offset `acc`):
/// as the window shows it, cut to the clips already open.
fn push_clip(open: &mut Vec<LogicalRect>, bounds: LogicalRect, acc: (f32, f32)) {
    let shown = LogicalRect {
        origin: LogicalPosition { x: bounds.origin.x - acc.0, y: bounds.origin.y - acc.1 },
        size: bounds.size,
    };
    let cut = open.last().map_or(shown, |top| intersect_logical_rects(shown, *top));
    open.push(cut);
}

/// The scroll frames both lists push that stand at another offset in the new list. A frame at
/// rest is in no map, so a frame that scrolled away from its rest (or back) is in one map only:
/// the offset of a frame a map does not hold is `(0, 0)`.
fn scroll_frames_of_both_lists_that_moved(
    old: &DisplayList,
    new: &DisplayList,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
) -> Vec<LocalScrollId> {
    fn at(map: &ScrollOffsetMap, id: LocalScrollId) -> (f32, f32) {
        map.get(&id).copied().unwrap_or((0.0, 0.0))
    }
    fn pushes(list: &DisplayList, id: LocalScrollId) -> bool {
        list.items.iter().any(|item| {
            matches!(item, DisplayListItem::PushScrollFrame { scroll_id, .. } if *scroll_id == id)
        })
    }
    let mut moved: Vec<LocalScrollId> = old_offsets
        .keys()
        .chain(new_offsets.keys())
        .filter(|id| at(old_offsets, **id) != at(new_offsets, **id))
        .filter(|id| pushes(old, **id) && pushes(new, **id))
        .copied()
        .collect();
    moved.sort_unstable();
    moved.dedup();
    moved
}

/// Where the items of the scroll frames `moved` stand in `items`: the first push of one, and the
/// number of items after the pop of the one that closes last. Everything between them is painted
/// elsewhere than the equal items of the other list say, and is never part of an equal prefix or
/// suffix.
fn span_of_scroll_frames(items: &[DisplayListItem], moved: &[LocalScrollId]) -> (usize, usize) {
    let mut open: Vec<bool> = Vec::new();
    let (mut first, mut last_pop) = (items.len(), None);
    for (at, item) in items.iter().enumerate() {
        match item {
            DisplayListItem::PushScrollFrame { scroll_id, .. } => {
                let is_moved = moved.contains(scroll_id);
                if is_moved {
                    first = first.min(at);
                }
                open.push(is_moved);
            }
            DisplayListItem::PopScrollFrame => {
                last_pop = if open.pop() == Some(true) { Some(at) } else { last_pop };
            }
            _ => {}
        }
    }
    (first, last_pop.map_or(0, |at| items.len() - 1 - at))
}

/// The damage of two lists that differ in the paint order of some plain fills and in nothing else
/// (a `z-index` that put one box over another): where two fills of a pair that swapped both paint.
///
/// A pixel is painted by the fills that cover it, in list order. It changes when the order of
/// two of them that cover it changes, so the pixels that change lie in the overlaps of the
/// pairs whose order is inverted, and nowhere else. The box that went under another is not
/// damaged where it shows on its own. `None`: the lists differ in something else, or what lies
/// between the first and the last change is more than fills and the stacking contexts around
/// them (a clip, a frame, a run of text), and the item diff damages each change as it is.
#[allow(clippy::too_many_lines)]
fn reordered_fills_damage(
    old: &DisplayList,
    new: &DisplayList,
    new_offsets: &ScrollOffsetMap,
) -> Option<Vec<LogicalRect>> {
    /// The fills a reorder is looked for among, first change to last.
    const MAX_SPAN: usize = 64;
    let (o, n) = (&old.items, &new.items);
    if o.len() != n.len() {
        return None;
    }
    // The place and the z index of a stacking context paint nothing by themselves.
    let same = |a: &DisplayListItem, b: &DisplayListItem| match (a, b) {
        (
            DisplayListItem::PushStackingContext { .. },
            DisplayListItem::PushStackingContext { .. },
        ) => true,
        _ => a.is_visually_equal(b),
    };
    let lo = (0..n.len()).find(|&i| !same(&o[i], &n[i]))?;
    let hi = (lo..n.len()).rev().find(|&i| !same(&o[i], &n[i]))?;
    if hi - lo >= MAX_SPAN {
        return None;
    }
    let is_fill = |item: &DisplayListItem| matches!(item, DisplayListItem::Rect { .. });
    let plain = |item: &DisplayListItem| {
        is_fill(item)
            || matches!(
                item,
                DisplayListItem::PushStackingContext { .. } | DisplayListItem::PopStackingContext
            )
    };
    if !(lo..=hi).all(|i| plain(&o[i]) && plain(&n[i])) {
        return None;
    }
    // Where each item of the new list stood in the old one: the place of the equal ones, and
    // for each fill that is not, the first still unclaimed fill of the old list that is equal.
    let changed: Vec<usize> = (lo..=hi).filter(|&i| !same(&o[i], &n[i])).collect();
    if !changed.iter().all(|&i| is_fill(&o[i]) && is_fill(&n[i])) {
        return None;
    }
    let mut was: Vec<usize> = (lo..=hi).collect();
    let mut claimed = vec![false; hi - lo + 1];
    for &i in &changed {
        let from = changed
            .iter()
            .copied()
            .find(|&j| !claimed[j - lo] && o[j].is_visually_equal(&n[i]))?;
        claimed[from - lo] = true;
        was[i - lo] = from;
    }
    // What is open around the first change: the offset the fills are painted at, the clips that
    // cut them. A frame with a matrix of its own is no place for this.
    let mut offsets: Vec<(f32, f32)> = vec![(0.0, 0.0)];
    let mut clips: Vec<LogicalRect> = Vec::new();
    for item in &n[..lo] {
        match item {
            DisplayListItem::PushClip { bounds, .. } => {
                push_clip(&mut clips, *bounds.inner(), *offsets.last().unwrap_or(&(0.0, 0.0)));
            }
            DisplayListItem::PopClip => {
                clips.pop();
            }
            DisplayListItem::PushScrollFrame { scroll_id, .. } => {
                let (ax, ay) = *offsets.last().unwrap_or(&(0.0, 0.0));
                let (sx, sy) = new_offsets.get(scroll_id).copied().unwrap_or((0.0, 0.0));
                offsets.push((ax + sx, ay + sy));
            }
            DisplayListItem::PopScrollFrame => {
                if offsets.len() > 1 {
                    offsets.pop();
                }
            }
            DisplayListItem::PushReferenceFrame { .. } | DisplayListItem::PopReferenceFrame => {
                return None;
            }
            _ => {}
        }
    }
    let at = *offsets.last().unwrap_or(&(0.0, 0.0));
    let fills: Vec<(usize, LogicalRect)> = (lo..=hi)
        .filter_map(|i| match &n[i] {
            DisplayListItem::Rect { bounds, .. } => Some((i, *bounds.inner())),
            _ => None,
        })
        .collect();
    let mut damage = Vec::new();
    for (a, (p, p_bounds)) in fills.iter().enumerate() {
        for (q, q_bounds) in &fills[a + 1..] {
            if was[*p - lo] < was[*q - lo] {
                continue;
            }
            // The two fills swapped: where both paint, with the fringe of the edges.
            let both = intersect_logical_rects(*p_bounds, *q_bounds);
            if both.size.width <= 0.0 || both.size.height <= 0.0 {
                continue;
            }
            let mut shown = LogicalRect {
                origin: LogicalPosition {
                    x: both.origin.x - at.0 - 1.0,
                    y: both.origin.y - at.1 - 1.0,
                },
                size: LogicalSize { width: both.size.width + 2.0, height: both.size.height + 2.0 },
            };
            if let Some(clip) = clips.last() {
                shown = intersect_logical_rects(shown, *clip);
                if shown.size.width <= 0.0 || shown.size.height <= 0.0 {
                    continue;
                }
            }
            damage.push(shown);
        }
    }
    Some(damage)
}

/// [`compute_display_list_damage`] + the translate hint. Returns
/// `(damage, moved_union)`; `moved_union` is `None` when nothing matched
/// the hint (caller falls back to plain damage).
/// Damage for a STRUCTURALLY changed display list (item count or item kinds
/// differ): the visually-equal PREFIX and SUFFIX are unchanged, so everything
/// that changed lies in the middle window — damage is the union of the OLD
/// and NEW middle windows' bounds, mapped to visual space through the scroll
/// stack. Sound for any localized insertion / removal / replacement; a change
/// that touches everything degrades to a full-window rect, which is what the
/// bail produced anyway.
///
/// A scroll frame of both lists that moved between them is no part of the equal prefix or
/// suffix, since a frame that moved paints its items elsewhere though they are equal: its items
/// are in the changed window and are damaged where they were and where they are. A frame only
/// one of the lists has (a scroll box that came or went with the change) is in that list's
/// changed window and is damaged at its own offset. Comparing the whole maps sent every rebuild
/// that added or dropped a scroll box (a ribbon tab's content, a popover) to a full repaint.
fn windowed_structural_damage(
    old: &DisplayList,
    new: &DisplayList,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
    values: FrameValues<'_>,
) -> Option<Vec<LogicalRect>> {
    let o = &old.items;
    let n = &new.items;
    let min_len = o.len().min(n.len());

    let mut prefix = 0;
    while prefix < min_len && o[prefix].is_visually_equal(&n[prefix]) {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < min_len - prefix
        && o[o.len() - 1 - suffix].is_visually_equal(&n[n.len() - 1 - suffix])
    {
        suffix += 1;
    }
    // A frame both lists push that stands elsewhere now paints its equal items elsewhere: they
    // are in the changed window, damaged where they were and where they are, and no frame that
    // moved is open at the edge of the prefix or of the suffix.
    let moved = scroll_frames_of_both_lists_that_moved(old, new, old_offsets, new_offsets);
    if !moved.is_empty() {
        let (first_old, after_old) = span_of_scroll_frames(o, &moved);
        let (first_new, after_new) = span_of_scroll_frames(n, &moved);
        prefix = prefix.min(first_old).min(first_new);
        suffix = suffix.min(after_old).min(after_new);
    }

    // The accumulated scroll offset at the prefix boundary (offsets are equal
    // between the frames, so one walk over the new list serves both).
    let mut stack: Vec<(f32, f32)> = vec![(0.0, 0.0)];
    // The reference frames open at the prefix boundary (the prefix items are
    // equal in both lists, so one walk serves both - with each frame's own
    // live matrix, which an animation may have moved in between).
    let mut frames_old = FrameStack::default();
    let mut frames_new = FrameStack::default();
    // The reach of the text shadows open at the prefix boundary (A2-cpu-29): a run in the
    // changed window under a shadow pushed in the equal prefix paints its halo that far past
    // its ink.
    let mut open_shadows: Vec<f32> = Vec::new();
    // The clips open at the prefix boundary, each cut to the ones around it, as the window shows them.
    let mut open_clips: Vec<LogicalRect> = Vec::new();
    for item in &n[..prefix] {
        match item {
            DisplayListItem::PushTextShadow { shadow } => {
                open_shadows.push(text_shadow_reach(core::slice::from_ref(shadow)));
            }
            DisplayListItem::PopTextShadow => {
                open_shadows.pop();
            }
            DisplayListItem::PushClip { bounds, .. } => {
                push_clip(&mut open_clips, *bounds.inner(), *stack.last().unwrap_or(&(0.0, 0.0)));
            }
            DisplayListItem::PopClip => {
                open_clips.pop();
            }
            DisplayListItem::PushScrollFrame { scroll_id, .. } => {
                let (ax, ay) = *stack.last().unwrap_or(&(0.0, 0.0));
                let (sx, sy) = new_offsets.get(scroll_id).copied().unwrap_or((0.0, 0.0));
                stack.push((ax + sx, ay + sy));
            }
            DisplayListItem::PopScrollFrame => {
                if stack.len() > 1 {
                    stack.pop();
                }
            }
            DisplayListItem::PushReferenceFrame {
                transform_key,
                bounds,
                initial_transform,
            } => {
                let (ax, ay) = *stack.last().unwrap_or(&(0.0, 0.0));
                let o = bounds.inner().origin;
                let at = LogicalPosition { x: o.x - ax, y: o.y - ay };
                frames_old.push(at, values.old_matrix(transform_key.id, *initial_transform));
                frames_new.push(at, values.new_matrix(transform_key.id, *initial_transform));
            }
            DisplayListItem::PopReferenceFrame => {
                frames_old.pop();
                frames_new.pop();
            }
            _ => {}
        }
    }

    // A text-shadow's extent is not representable per item (the shadow
    // paints around every glyph run until the Pop) — if EITHER changed
    // window contains one, bail to the full-repaint path rather than
    // under-damage the fringe. This must abort the WHOLE fallback: bailing
    // from just one window's union would return the other window's rect as
    // if it were complete coverage.
    let shadow_in_window = o[prefix..o.len() - suffix]
        .iter()
        .chain(n[prefix..n.len() - suffix].iter())
        .any(|i| matches!(i, DisplayListItem::PushTextShadow { .. }));
    if shadow_in_window {
        return diff_bailed(values, "a text shadow inside the changed window");
    }

    // What of the windows is the same in both lists, in the same context, is not damaged.
    let refine = values.switches.dl_diff_refine;
    let matched = if refine { match_the_window(old, new, prefix, suffix, values, old_offsets, new_offsets) } else { None };
    let (old_handling, new_handling) = match &matched {
        Some((a, b, _)) => (Some(a.as_slice()), Some(b.as_slice())),
        None => (None, None),
    };

    // PER-ITEM rects for the middle window of one list, tracking Push/Pop
    // inside it. This used to union the whole window into ONE rect per side —
    // sound, but as coarse as the window: an Enter in a TextArea unioned the
    // full-width HitTestArea in with the ~60px-wide moved lines and damaged
    // 375×48 where ~60×48 changed. Per-item rects (coalesced below) cover the
    // same changed pixels exactly: every pixel a window item painted, before
    // or after, lies in its own item's rect, and every pixel BETWEEN window
    // items belongs to visually-equal prefix/suffix items, which by
    // definition did not change.
    let mut damage: Vec<LogicalRect> = Vec::new();
    let mut skipped_nonpainting = false;
    // A window item under a perspective transform: no rect covers its image.
    let mut unmappable = false;
    // `all` is one list and `window` its changed middle: a frame pushed inside the window is
    // read down to its pop, which may lie past the window (in the equal suffix).
    // A frame's live matrices where the caller passed none: every frame as its push built it.
    let built_only: HashMap<usize, azul_core::transform::ComputedTransform3D> = HashMap::new();
    let mut collect_window = |list: &DisplayList,
                              window: core::ops::Range<usize>,
                              handling: Option<&[WindowItem]>,
                              offsets: &ScrollOffsetMap,
                              frames: &FrameStack,
                              live_values: Option<&HashMap<usize, azul_core::transform::ComputedTransform3D>>,
                              live: &dyn Fn(
        usize,
        azul_core::transform::ComputedTransform3D,
    ) -> azul_core::transform::ComputedTransform3D| {
        let first = window.start;
        let all = &list.items;
        let index = list.frame_index();
        let mut stack = stack.clone();
        let mut frames = frames.clone();
        // The shadows of the prefix that are still open (a push inside a window was ruled
        // out above; a pop inside it closes one of the prefix's).
        let mut shadows = open_shadows.clone();
        let mut clips = open_clips.clone();
        for at in window {
            let item = &all[at];
            match item {
                DisplayListItem::PushClip { bounds, .. } => {
                    push_clip(&mut clips, *bounds.inner(), *stack.last().unwrap_or(&(0.0, 0.0)));
                }
                DisplayListItem::PopClip => {
                    clips.pop();
                }
                DisplayListItem::PushReferenceFrame {
                    transform_key,
                    bounds,
                    initial_transform,
                } => {
                    let (ax, ay) = *stack.last().unwrap_or(&(0.0, 0.0));
                    let o = bounds.inner().origin;
                    frames.push(
                        LogicalPosition { x: o.x - ax, y: o.y - ay },
                        live(transform_key.id, *initial_transform),
                    );
                }
                DisplayListItem::PopTextShadow => {
                    shadows.pop();
                }
                DisplayListItem::PopReferenceFrame => frames.pop(),
                DisplayListItem::PushScrollFrame { scroll_id, .. } => {
                    let (ax, ay) = *stack.last().unwrap_or(&(0.0, 0.0));
                    let (sx, sy) = offsets.get(scroll_id).copied().unwrap_or((0.0, 0.0));
                    stack.push((ax + sx, ay + sy));
                }
                DisplayListItem::PopScrollFrame
                    if stack.len() > 1 => {
                        stack.pop();
                    }
                _ => {}
            }
            // An item the other list has the same of, where it is: nothing of it changed. A flat
            // fill that only changed its size is damaged by what the two sizes do not share.
            if let Some(handling) = handling {
                match &handling[at - first] {
                    WindowItem::Matched => {
                        skipped_nonpainting = true;
                        continue;
                    }
                    WindowItem::Pieces(pieces) => {
                        let (ox, oy) = *stack.last().unwrap_or(&(0.0, 0.0));
                        for piece in pieces {
                            let visual = LogicalRect {
                                origin: LogicalPosition {
                                    x: piece.origin.x - ox,
                                    y: piece.origin.y - oy,
                                },
                                size: piece.size,
                            };
                            match frames.map(visual) {
                                Some(painted) => damage.push(painted),
                                None => unmappable = true,
                            }
                        }
                        skipped_nonpainting = true;
                        continue;
                    }
                    WindowItem::Own => {}
                }
            }
            // Items that never RASTERIZE never produce paint damage — the
            // same rule as the paired path's refinement: hit testing and
            // PDF/a11y metadata read the NEW display list, no pixels are
            // involved. In the union days their (viewport-sized) rects were
            // absorbed anyway; per-item they WOULD dominate the result.
            // Items that never RASTERIZE never produce paint damage, and
            // that covers STRUCTURE as well as metadata. A stacking context
            // carries a region, a scroll frame carries an offset and a clip
            // restricts what the items inside it show; none of the three
            // paints a pixel of its own, and the items they wrap are in this
            // same window carrying their own rects. Their bounds are the
            // CONTAINER's, so counting them makes the damage as wide as the
            // box whatever changed inside it - a text area's Enter came out
            // the field's full 392px where 64px of text had moved. The
            // paired path draws the same line; this one drew it only around
            // hit areas and text metadata.
            if refine
                && matches!(
                    item,
                    DisplayListItem::HitTestArea { .. }
                        | DisplayListItem::TextLayout { .. }
                        | DisplayListItem::PushStackingContext { .. }
                        | DisplayListItem::PushScrollFrame { .. }
                        | DisplayListItem::PushClip { .. }
                )
            {
                skipped_nonpainting = true;
                continue;
            }
            // INK bounds, not box bounds: a box-shadow's blur/spread and a
            // glyph run's overhang paint OUTSIDE `bounds()`. Unioning the
            // un-expanded rects left the moved shadow's fringe stale — the
            // Switch toggle's 2830 stale px — and, for Text, the LCD
            // subpixel fringe one column outside the box.
            // A frame in the window is damaged by what it PAINTS (its box and everything down
            // to its pop), not by its box alone: its matrix may be what changed, and what it
            // paints past its box (an overflowing child, a shadow) can lie in the equal
            // suffix, where no item is damaged. With the frames INSIDE it where their
            // matrices paint them (`FrameIndex::extent_with`, A1-37): the extent of the items
            // where they are laid out missed a card moved by `translate(-100, 0)` inside the
            // frame by 100 px. A matrix with perspective inside it: no rect covers it.
            let painted = match item {
                DisplayListItem::PushReferenceFrame { .. } => {
                    let extent = index.extent_with(all, at, live_values.unwrap_or(&built_only));
                    if extent.is_none() {
                        unmappable = true;
                    }
                    extent
                }
                // (A run's ink as the list knows it, A3-core-26.)
                _ => list.visual_bounds_of(at).or_else(|| item.bounds()),
            };
            let Some(b) = painted else {
                continue;
            };
            let (ox, oy) = *stack.last().unwrap_or(&(0.0, 0.0));
            let mut visual = LogicalRect {
                origin: LogicalPosition {
                    x: b.origin.x - ox,
                    y: b.origin.y - oy,
                },
                size: b.size,
            };
            // Mirror the paired path's rule: LCD subpixel AA (the shipping
            // default) bleeds 1 logical px past the glyph ink.
            // Under text shadows that are open: by the halo, their reach and the slack
            // (A2-cpu-29), as the paired path does.
            if matches!(item, DisplayListItem::Text { .. }) {
                let pad = shadows
                    .iter()
                    .fold(1.0_f32, |pad, reach| pad.max(reach + TEXT_SHADOW_DAMAGE_SLACK));
                visual.origin.x -= pad;
                visual.origin.y -= pad;
                visual.size.width += 2.0 * pad;
                visual.size.height += 2.0 * pad;
            }
            // Under the clips that are open, as the rasteriser paints it: an item scrolled out of
            // its box, or cut by it, is damaged by what shows.
            if frames.frames.is_empty() {
                if let Some(clip) = clips.last() {
                    visual = intersect_logical_rects(visual, *clip);
                    if visual.size.width <= 0.0 || visual.size.height <= 0.0 {
                        continue;
                    }
                }
            }
            match frames.map(visual) {
                Some(painted) => damage.push(painted),
                None => unmappable = true,
            }
        }
    };

    collect_window(
        old,
        prefix..o.len() - suffix,
        old_handling,
        old_offsets,
        &frames_old,
        values.old,
        &|key, built| values.old_matrix(key, built),
    );
    collect_window(
        new,
        prefix..n.len() - suffix,
        new_handling,
        new_offsets,
        &frames_new,
        values.new,
        &|key, built| values.new_matrix(key, built),
    );
    if unmappable {
        return diff_bailed(values, "an item under a matrix with perspective in the changed window");
    }

    if damage.is_empty() {
        // Every window item was a non-painting one (hit areas, metadata):
        // nothing rasterizes differently, so there is genuinely no paint
        // damage — the same `Some(empty)` the paired path produces for a
        // HitTestArea-only change.
        if skipped_nonpainting {
            return Some(damage);
        }
        // A window of only Push/Pop pairs (no bounds-carrying item) still
        // changed structure somewhere — be conservative rather than claim
        // "no damage".
        return diff_bailed(values, "the changed window holds only pushes and pops");
    }
    // What the items of the windows damage by their bounds, told apart by what is painted there.
    if let (true, Some((_, _, partner))) = (
        refine && damage.len() <= PIXEL_MODEL_MAX_CANDIDATES,
        &matched,
    ) {
        let (wo, wn) = (o.len() - suffix - prefix, n.len() - suffix - prefix);
        let mut old_pair: Vec<Option<u64>> = vec![None; wo];
        let mut new_pair: Vec<Option<u64>> = vec![None; wn];
        for (i, p) in partner.iter().enumerate() {
            if let Some(j) = p {
                old_pair[i] = Some((i as u64) << 2);
                new_pair[*j] = Some((i as u64) << 2);
            }
        }
        let frame = values.frame.map(|size| LogicalRect { origin: LogicalPosition { x: 0.0, y: 0.0 }, size });
        let ops = (
            pixel_ops(old, prefix..o.len() - suffix, old_offsets, &|key, built| values.old_matrix(key, built), &old_pair, 1, frame, &damage),
            pixel_ops(new, prefix..n.len() - suffix, new_offsets, &|key, built| values.new_matrix(key, built), &new_pair, 3, frame, &damage),
        );
        if let (Some(old_ops), Some(new_ops)) = ops {
            if let Some(tight) = pixel_model_damage(&damage, &old_ops, &new_ops) {
                if values.switches.blit_debug {
                    eprintln!("[dldiff] pixel model: {} candidate rect(s) -> {} rect(s)", damage.len(), tight.len());
                    if old_ops.len().max(new_ops.len()) <= 40 {
                        eprintln!("[dldiff]   candidates {damage:?}");
                        eprintln!("[dldiff]   old ops {old_ops:?}");
                        eprintln!("[dldiff]   new ops {new_ops:?}");
                    }
                }
                damage = tight;
                if damage.is_empty() {
                    return Some(damage);
                }
            }
        }
    }
    cut_to_the_frame(&mut damage, values);
    coalesce_damage_rects(&mut damage);
    Some(damage)
}

/// Map the damage rects `damage[*mapped..]`, found in the coordinates of the
/// items inside the open frames, to where they are painted: through the new
/// list's frames, and through the old list's where they differ (a rect then
/// covers both places). `false` for a frame with perspective (no rect image:
/// the caller repaints whole).
fn map_through_frames(
    damage: &mut Vec<LogicalRect>,
    mapped: &mut usize,
    frames_old: &FrameStack,
    frames_new: &FrameStack,
) -> bool {
    if frames_new.frames.is_empty() && frames_old.frames.is_empty() {
        *mapped = damage.len();
        return true;
    }
    let mut extra = Vec::new();
    for r in &mut damage[*mapped..] {
        let (Some(n), Some(o)) = (frames_new.map(*r), frames_old.map(*r)) else {
            return false;
        };
        *r = n;
        if o != n {
            extra.push(o);
        }
    }
    damage.extend(extra);
    *mapped = damage.len();
    true
}

#[must_use]
pub fn compute_display_list_damage_translated(
    old: &DisplayList,
    new: &DisplayList,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
    hint: Option<&TranslateHint>,
) -> Option<(Vec<LogicalRect>, Option<LogicalRect>)> {
    compute_display_list_damage_impl(
        old,
        new,
        old_offsets,
        new_offsets,
        hint,
        FrameValues::default(),
    )
}

/// [`compute_display_list_damage_translated`] with the reference frames'
/// live matrices of both frames ([`FrameValues`]) - what the CPU backends
/// call: a change under an animated frame is damaged where the frame paints
/// it in each of the two frames.
#[must_use]
pub fn compute_display_list_damage_live(
    old: &DisplayList,
    new: &DisplayList,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
    hint: Option<&TranslateHint>,
    values: FrameValues<'_>,
) -> Option<(Vec<LogicalRect>, Option<LogicalRect>)> {
    compute_display_list_damage_impl(old, new, old_offsets, new_offsets, hint, values)
}

/// Compute damage rects by comparing two display lists item by item.
///
/// Returns a list of bounding rects that need repainting, or `None` if a
/// full repaint is required (structural change, different item count, etc.).
///
/// The comparison is conservative: any item whose bounds or content changed
/// produces a damage rect covering both the old and new bounds.
///
/// The returned rects are in VIEWPORT space. Items inside a scroll frame are
/// stored at CONTENT coords but render at `pos - scroll_offset`, so a changed
/// item's bounds are projected through the accumulated scroll offset of its
/// enclosing frame(s) — the OLD item through `old_offsets` (where its pixels
/// were on screen), the NEW item through `new_offsets` (where they will be).
/// Without this projection, damage for items inside a scrolled frame lands at
/// the content-space position (off by exactly the scroll offset), so the
/// consumer repaints the wrong band and the changed item stays visually stale.
///
/// This is the diff with the shipping switches (`PaintSwitches::default()`); the backends
/// call [`compute_display_list_damage_live`], whose [`FrameValues`] carry their window's.
#[must_use]
pub fn compute_display_list_damage(
    old: &DisplayList,
    new: &DisplayList,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
) -> Option<Vec<LogicalRect>> {
    compute_display_list_damage_impl(
        old,
        new,
        old_offsets,
        new_offsets,
        None,
        FrameValues::default(),
    )
    .map(|(damage, _moved)| damage)
}

/// What the damage of a run under a CHANGED text shadow is widened by on top of the shadow's
/// reach, logical px. The blur radius and the spread are each rounded up to whole device
/// pixels when the shadow is drawn (`shadow_blur_radius`, the `spread.ceil()` of
/// `render_text_shadow`, the rim of `dilate_disk`: 2.5 device px in all), and the edge of a
/// run hangs a fraction of a pixel past its ink (the text fringe of the item diff). Enough
/// from a scale of 1 up.
const TEXT_SHADOW_DAMAGE_SLACK: f32 = 3.0;

#[allow(clippy::too_many_lines)]
fn compute_display_list_damage_impl(
    old: &DisplayList,
    new: &DisplayList,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
    hint: Option<&TranslateHint>,
    values: FrameValues<'_>,
) -> Option<(Vec<LogicalRect>, Option<LogicalRect>)> {
    // Different item counts: a LOCALIZED structural change (a paragraph that
    // now wraps to one more line emits one more Text item, an inserted node,
    // a removed one). This used to bail to a full-window repaint — which is
    // how retyping a paragraph's text repainted the whole window whenever
    // the new text changed the LINE COUNT (font-metrics dependent: DejaVu
    // wraps where Helvetica does not, so the same scenario was green on
    // macOS and red on ubuntu). The windowed fallback below damages the
    // changed middle instead.
    if old.items.len() != new.items.len() {
        if values.switches.blit_debug {
            eprintln!(
                "[dldiff] item count {} -> {}: the changed window is damaged",
                old.items.len(),
                new.items.len()
            );
        }
        return windowed_structural_damage(old, new, old_offsets, new_offsets, values)
            .map(|damage| (damage, None));
    }

    // A blit moves the pixels of the window by one delta and drags whatever a reference frame
    // paints in the way. A frame that does is no place for the hint at all: no item is taken as
    // moved, so nothing is blitted and the diff damages the old and the new place of each change.
    let hint = hint.filter(|h| {
        let frame_in_the_way = reference_frame_in_the_way(old, new, h, values);
        let clip_in_the_way = clip_in_the_way(old, new, h);
        if (frame_in_the_way || clip_in_the_way) && values.switches.blit_debug {
            eprintln!(
                "[dldiff] {} where the blit moves pixels: no blit",
                if frame_in_the_way { "a reference frame paints" } else { "a clip cuts" }
            );
        }
        !(frame_in_the_way || clip_in_the_way)
    });

    // Fills that swapped their paint order (a `z-index`): damaged where the pairs that swapped overlap.
    if hint.is_none() && values.switches.dl_diff_refine {
        if let Some(damage) = reordered_fills_damage(old, new, new_offsets) {
            return Some((damage, None));
        }
    }

    let mut damage = Vec::new();
    let mut moved_union: Option<LogicalRect> = None;

    // Accumulated (old, new) scroll offsets of the enclosing frames. The two
    // lists are structurally identical (discriminants checked below), so one
    // stack driven by the new list tracks both.
    let mut offset_stack: Vec<((f32, f32), (f32, f32))> = vec![((0.0, 0.0), (0.0, 0.0))];
    // The reference frames open in each list. An item's damage is found in
    // its own coordinates and leaves its iteration through these (`mapped`
    // counts the rects already in window space): the next iteration maps
    // what this one added before it pushes or pops a frame of its own.
    let mut frames_old = FrameStack::default();
    let mut frames_new = FrameStack::default();
    let mut mapped = 0usize;
    // The text shadows open at the current item: how far the old and the new shadow paint
    // past a run (`text_shadow_reach`), and whether the shadow differs between the two lists.
    let mut shadows: Vec<(f32, f32, bool)> = Vec::new();

    // What each item added, for `AZ_BLIT_DEBUG`: the rects it pushed, printed with the next item.
    let mut traced = 0usize;
    let mut traced_kind = String::new();
    for (idx, (old_item, new_item)) in old.items.iter().zip(new.items.iter()).enumerate() {
        if values.switches.blit_debug {
            if damage.len() > traced {
                eprintln!("[dldiff] item {} {traced_kind}: {:?}", idx.wrapping_sub(1), &damage[traced..]);
            }
            traced = damage.len();
            traced_kind = format!("{new_item:?}").split([' ', '{', '(']).next().unwrap_or("?").to_string();
        }
        // Compare discriminant first (cheap)
        if std::mem::discriminant(old_item) != std::mem::discriminant(new_item) {
            // Structural change with equal counts — same windowed fallback as
            // the count-mismatch case above.
            if values.switches.blit_debug {
                eprintln!(
                    "[dldiff] item {idx} is {:?} and was {:?}: the changed window is damaged",
                    std::mem::discriminant(new_item),
                    std::mem::discriminant(old_item)
                );
            }
            return windowed_structural_damage(old, new, old_offsets, new_offsets, values)
                .map(|damage| (damage, None));
        }
        if !map_through_frames(&mut damage, &mut mapped, &frames_old, &frames_new) {
            return diff_bailed(values, "a reference frame with perspective");
        }
        match (old_item, new_item) {
            (
                DisplayListItem::PushReferenceFrame {
                    transform_key: ok,
                    bounds: ob,
                    initial_transform: ot,
                },
                DisplayListItem::PushReferenceFrame {
                    transform_key: nk,
                    bounds: nb,
                    initial_transform: nt,
                },
            ) => {
                let (acc_old, acc_new) = *offset_stack.last().unwrap_or(&((0.0, 0.0), (0.0, 0.0)));
                let at = |b: LogicalPosition, acc: (f32, f32)| LogicalPosition {
                    x: b.x - acc.0,
                    y: b.y - acc.1,
                };
                let (live_old, live_new) = (values.old_matrix(ok.id, *ot), values.new_matrix(nk.id, *nt));
                frames_old.push(at(ob.inner().origin, acc_old), live_old);
                frames_new.push(at(nb.inner().origin, acc_new), live_new);
                // A frame that moves its content by a translation (or not at all) and kept its
                // origin, its key and its matrix paints its content where it did. The size of
                // its box is of no use to the paint then: a sticky header whose box grew with
                // the window changes where its own items changed, not as a whole.
                let only_the_box_grew = values.switches.dl_diff_refine
                    && ok == nk
                    && live_old.m == live_new.m
                    && ob.inner().origin == nb.inner().origin
                    && is_a_translation(&live_old.m);
                if only_the_box_grew {
                    continue;
                }
                if !old_item.is_visually_equal(new_item) {
                    // A transform that changed moves the frame's whole
                    // content: damaged where it was and where it is.
                    // What the frame paints, with the frames INSIDE it where their matrices
                    // paint them (`FrameIndex::extent_with`, A1-37; the list's index answers
                    // without a walk from the push to the pop). `None`: a matrix with
                    // perspective inside it, which no rect covers.
                    let built_only = HashMap::new();
                    // (As points, `FrameIndex::hull_with`: the box is taken once, after the
                    // frame's own matrix and the frames around it - `FrameStack::map_hull`.)
                    let content = |list: &DisplayList,
                                   live: Option<&HashMap<usize, azul_core::transform::ComputedTransform3D>>,
                                   acc: (f32, f32)| {
                        let mut hull = list.frame_index().hull_with(
                            &list.items,
                            idx,
                            live.unwrap_or(&built_only),
                            COMPOSITE_REACH,
                        )?;
                        for point in &mut hull {
                            point.0 -= acc.0;
                            point.1 -= acc.1;
                        }
                        Some(hull)
                    };
                    let (Some(a), Some(b)) = (
                        content(old, values.old, acc_old).and_then(|c| frames_old.map_hull(&c)),
                        content(new, values.new, acc_new).and_then(|c| frames_new.map_hull(&c)),
                    ) else {
                        return diff_bailed(values, "a reference frame with perspective (changed transform)");
                    };
                    damage.push(a);
                    damage.push(b);
                    mapped = damage.len();
                }
                continue;
            }
            (DisplayListItem::PopReferenceFrame, _) => {
                frames_old.pop();
                frames_new.pop();
                continue;
            }
            _ => {}
        }
        // An item inside a reference frame is painted where the frame's matrix puts it. The
        // delta of a layout move is a move of its position in the frame's own space, which the
        // matrix turns into another move in the window (or none): such an item is never "moved
        // by the hint", and its change is damaged where it was and where it is.
        let hint = if frames_old.frames.is_empty() && frames_new.frames.is_empty() {
            hint
        } else {
            None
        };

        match new_item {
            DisplayListItem::PushScrollFrame { scroll_id, .. } => {
                let (acc_old, acc_new) = *offset_stack.last().unwrap_or(&((0.0, 0.0), (0.0, 0.0)));
                // The OLD frame's own id for the old offsets: the pair is of one kind, not
                // necessarily of one id (a frame rebuilt under another id kept the old one's
                // place in the list).
                let old_id = match old_item {
                    DisplayListItem::PushScrollFrame { scroll_id: old_id, .. } => old_id,
                    _ => scroll_id,
                };
                let o = old_offsets.get(old_id).copied().unwrap_or((0.0, 0.0));
                let n = new_offsets.get(scroll_id).copied().unwrap_or((0.0, 0.0));
                offset_stack.push((
                    (acc_old.0 + o.0, acc_old.1 + o.1),
                    (acc_new.0 + n.0, acc_new.1 + n.1),
                ));
            }
            DisplayListItem::PopScrollFrame
                if offset_stack.len() > 1 => {
                    offset_stack.pop();
                }
            _ => {}
        }

        // A text shadow that changed (a halo's colour, its width) repaints every run down
        // to its pop: where the old shadow painted and where the new one paints, the run's
        // ink widened by the shadow's reach. The push itself has no bounds and the runs
        // under it are equal, so nothing below damages them: the frame was idle, or - in
        // a view whose diff found anything else - kept the old halo.
        match (old_item, new_item) {
            (
                DisplayListItem::PushTextShadow { shadow: old_shadow },
                DisplayListItem::PushTextShadow { shadow: new_shadow },
            ) => {
                shadows.push((
                    text_shadow_reach(core::slice::from_ref(old_shadow)),
                    text_shadow_reach(core::slice::from_ref(new_shadow)),
                    old_shadow != new_shadow,
                ));
                continue;
            }
            (DisplayListItem::PopTextShadow, _) => {
                shadows.pop();
                continue;
            }
            (DisplayListItem::Text { .. }, DisplayListItem::Text { .. }) => {
                let (acc_old, acc_new) = *offset_stack.last().unwrap_or(&((0.0, 0.0), (0.0, 0.0)));
                for &(old_reach, new_reach, _) in shadows.iter().filter(|shadow| shadow.2) {
                    for (run, acc, reach) in
                        [(old, acc_old, old_reach), (new, acc_new, new_reach)]
                    {
                        if let Some(ink) = run.visual_bounds_of(idx) {
                            let grow = reach + TEXT_SHADOW_DAMAGE_SLACK;
                            damage.push(LogicalRect {
                                origin: LogicalPosition {
                                    x: ink.origin.x - acc.0 - grow,
                                    y: ink.origin.y - acc.1 - grow,
                                },
                                size: LogicalSize {
                                    width: 2.0f32.mul_add(grow, ink.size.width),
                                    height: 2.0f32.mul_add(grow, ink.size.height),
                                },
                            });
                        }
                    }
                }
            }
            _ => {}
        }

        // Compare full visual content, not just bounds — a color or text
        // change within the same bounds must still produce a damage rect.
        // Use visual_bounds() to include effects like box-shadow extent.
        if !old_item.is_visually_equal(new_item) {
            // A view whose content only scrolled is moved (or damaged) by
            // its shift (`collect_virtual_view_shifts`), not repainted
            // whole here: the folder view of a file browser damaged its
            // whole box on every wheel step.
            let (acc_old, acc_new) = *offset_stack.last().unwrap_or(&((0.0, 0.0), (0.0, 0.0)));
            if view_only_scrolled(
                old_item,
                new_item,
                acc_old == acc_new,
                !frames_new.frames.is_empty(),
            ) {
                continue;
            }
            let refine = values.switches.dl_diff_refine;
            // A blit moves the pixels of its region by the hint's delta. An item that lies in
            // the region and is not exactly the old one moved by that delta (it changed, or it
            // slid by another delta) is not taken as moved, and its old pixels are not where
            // its old bounds say but one delta further: the blit dragged them there. What
            // stands at the old bounds now is what the blit dragged from the other side, which
            // is right for the items that moved by the delta and for the vacated strips the
            // blit repaints. So the copy of the old pixels is damaged too, and the refinements
            // that read "the old pixels are where the old item was" (the strips of a resized
            // rect, the bands of a border, ...) do not apply to it.
            let dragged_to = hint.and_then(|h| {
                let ob = old.visual_bounds_of(idx)?;
                let inside = intersect_logical_rects(ob, h.region_old);
                let touches = inside.size.width > 0.0 && inside.size.height > 0.0;
                (touches && !items_equal_translated(old_item, new_item, h.delta)).then_some((ob, h.delta))
            });
            let dragged = dragged_to.is_some();
            // Items that never RASTERIZE must never produce PAINT damage.
            // The root's HitTestArea resizes with the window (640→680 =
            // a full-viewport "change") and TextLayout is PDF/a11y
            // metadata — both were forcing 100% repaints on every resize.
            // Hit testing and metadata consumers read the NEW display list
            // directly; no pixels are involved.
            if refine
                && matches!(
                    new_item,
                    DisplayListItem::HitTestArea { .. } | DisplayListItem::TextLayout { .. }
                )
            {
                continue;
            }
            // A Border whose widths are all None/absent paints NOTHING —
            // the generator emits one per node regardless, and a resize of
            // a borderless node's Border item was damaging its whole rect
            // (the viewport, for the root).
            if let (
                DisplayListItem::Border { widths: ow, .. },
                DisplayListItem::Border { widths: nw, .. },
            ) = (old_item, new_item)
            {
                if refine {
                    // Sides have distinct wrapper types; small duplication
                    // (same inner PixelValue) beats a generic bound here.
                    let paints = |w: &crate::solver3::display_list::StyleBorderWidths| {
                        w.top.as_ref().map_or(0.0, |v| {
                            v.get_property()
                                .map_or(0.0, |x| x.inner.to_pixels_internal(0.0, 16.0, 16.0))
                        }) > 0.0
                            || w.right.as_ref().map_or(0.0, |v| {
                                v.get_property()
                                    .map_or(0.0, |x| x.inner.to_pixels_internal(0.0, 16.0, 16.0))
                            }) > 0.0
                            || w.bottom.as_ref().map_or(0.0, |v| {
                                v.get_property()
                                    .map_or(0.0, |x| x.inner.to_pixels_internal(0.0, 16.0, 16.0))
                            }) > 0.0
                            || w.left.as_ref().map_or(0.0, |v| {
                                v.get_property()
                                    .map_or(0.0, |x| x.inner.to_pixels_internal(0.0, 16.0, 16.0))
                            }) > 0.0
                    };
                    if !paints(ow) && !paints(nw) {
                        continue;
                    }
                } else {
                    // fall through to plain damage below
                }
            }
            // PushStackingContext carries region metadata (bounds + z);
            // its geometry change does not itself paint — children carry
            // their own damage. (Same class as HitTestArea.)
            if refine && matches!(new_item, DisplayListItem::PushStackingContext { .. }) {
                continue;
            }
            // A scroll frame is an OFFSET, not a paint: the rasteriser does
            // not clip at it (the `PushClip` in front of an ordinary frame
            // does, and damages its own change as strips below), and the items
            // inside carry their own damage at their own (window) positions,
            // moved or not. So the same frame paints nothing by itself, wherever
            // its clip went - the page's frame (the viewport's, as large as the
            // window) damaged the whole window on every resize, and a pane's
            // frame pushed down by a growing ribbon its whole pane per frame.
            // Its offset is the offset stack's (above).
            if refine {
                if let (
                    DisplayListItem::PushScrollFrame { scroll_id: os, .. },
                    DisplayListItem::PushScrollFrame { scroll_id: ns, .. },
                ) = (old_item, new_item)
                {
                    if os == ns {
                        continue;
                    }
                }
            }
            let (acc_old, acc_new) = *offset_stack.last().unwrap_or(&((0.0, 0.0), (0.0, 0.0)));
            // A SOLID rect that only changed SIZE (same origin, color,
            // radius) — the width:100% root background on every resize —
            // damages only its SYMMETRIC DIFFERENCE: pixels inside both old
            // and new are identical (uniform fill), so old∪new (the whole
            // viewport, forcing a full repaint per resize) over-damages by
            // exactly the intersection. Emit the exposed right/bottom (or
            // shrunk) strips instead.
            // Same-origin size-only change of a CLIP: the intersection kept
            // its clipping; only the delta strips can newly show or hide
            // content. (A moved clip falls through to full old∪new.)
            if let (
                DisplayListItem::PushClip {
                    bounds: ob,
                    border_radius: obr,
                },
                DisplayListItem::PushClip {
                    bounds: nb,
                    border_radius: nbr,
                },
            ) = (old_item, new_item)
            {
                if refine && !dragged {
                    let same_origin = (ob.0.origin.x - nb.0.origin.x).abs() < 0.01
                        && (ob.0.origin.y - nb.0.origin.y).abs() < 0.01;
                    // A clip shows the same pixels of what is inside it
                    // wherever both its old and new rect lie; only where one
                    // covers and the other does not can content newly show
                    // or hide (what moved inside carries its own damage).
                    // Rounded corners move with a moved clip, so a moved
                    // rounded clip keeps the plain old-and-new damage. A pane
                    // pushed down by a ribbon damaged its clip whole.
                    let blitted =
                        hint.is_some_and(|h| items_equal_translated(old_item, new_item, h.delta));
                    // The same clip with other corners: what it clips changes in the squares at
                    // its corners (the rounded corners are painted back over the content in
                    // boxes of the radius, `RoundedClip`), and nowhere else.
                    if !blitted && only_the_corners_differ(old_item, new_item) {
                        let (old_radii, new_radii) = (radii_of(obr), radii_of(nbr));
                        damage.extend(corner_squares(ob.0, acc_old, old_radii, new_radii));
                        if acc_old != acc_new {
                            damage.extend(corner_squares(nb.0, acc_new, old_radii, new_radii));
                        }
                        continue;
                    }
                    if obr == nbr && (same_origin || obr.is_zero()) && !blitted {
                        let at = |r: LogicalRect, acc: (f32, f32)| LogicalRect {
                            origin: LogicalPosition {
                                x: r.origin.x - acc.0,
                                y: r.origin.y - acc.1,
                            },
                            size: r.size,
                        };
                        let o = at(ob.0, acc_old);
                        let nr = at(nb.0, acc_new);
                        damage.extend(rect_minus(o, nr));
                        damage.extend(rect_minus(nr, o));
                        continue;
                    }
                } else {
                    // plain damage below
                }
            }
            // A square border paints its edges and nothing inside them: a
            // bordered box that moved or changed size changed only the bands
            // it painted and the bands it paints (what lies inside carries its
            // own damage). A bordered pane under a growing ribbon damaged its
            // whole box per frame. A border moved by the blit's delta is the
            // blit's (below).
            if let (
                DisplayListItem::Border {
                    bounds: ob,
                    widths: ow,
                    border_radius: obr,
                    ..
                },
                DisplayListItem::Border {
                    bounds: nb,
                    widths: nw,
                    border_radius: nbr,
                    ..
                },
            ) = (old_item, new_item)
            {
                let blitted =
                    hint.is_some_and(|h| items_equal_translated(old_item, new_item, h.delta));
                // The same border with other corners: the ring differs in the squares at the
                // corners only.
                if refine && !dragged && !blitted && only_the_corners_differ(old_item, new_item) {
                    let (old_radii, new_radii) = (style_radii_of(obr, ob.0), style_radii_of(nbr, nb.0));
                    damage.extend(corner_squares(ob.0, acc_old, old_radii, new_radii));
                    if acc_old != acc_new {
                        damage.extend(corner_squares(nb.0, acc_new, old_radii, new_radii));
                    }
                    continue;
                }
                if refine && !dragged && !blitted && radius_is_zero(obr) && radius_is_zero(nbr) {
                    let at = |r: LogicalRect, acc: (f32, f32)| LogicalRect {
                        origin: LogicalPosition {
                            x: r.origin.x - acc.0,
                            y: r.origin.y - acc.1,
                        },
                        size: r.size,
                    };
                    damage.extend(border_bands(at(ob.0, acc_old), ow));
                    damage.extend(border_bands(at(nb.0, acc_new), nw));
                    continue;
                }
            }
            // A gradient whose colour is constant along one axis (a left to
            // right sheen is the same colour down every column): a box that
            // moved or changed size ALONG that axis only shows the same colour
            // wherever its old and new rect overlap, like a flat fill.
            if let (
                DisplayListItem::LinearGradient {
                    bounds: ob,
                    gradient: og,
                    border_radius: obr,
                },
                DisplayListItem::LinearGradient {
                    bounds: nb,
                    gradient: ng,
                    border_radius: nbr,
                },
            ) = (old_item, new_item)
            {
                let blitted =
                    hint.is_some_and(|h| items_equal_translated(old_item, new_item, h.delta));
                if refine && !dragged && !blitted && og == ng && obr == nbr && obr.is_zero() {
                    let (o, nr) = (ob.0, nb.0);
                    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
                    let along = match gradient_constant_axis(&og.direction) {
                        Some(GradientAxis::Vertical) => {
                            near(o.origin.x, nr.origin.x) && near(o.size.width, nr.size.width)
                        }
                        Some(GradientAxis::Horizontal) => {
                            near(o.origin.y, nr.origin.y) && near(o.size.height, nr.size.height)
                        }
                        None => false,
                    };
                    if along {
                        let at = |r: LogicalRect, acc: (f32, f32)| LogicalRect {
                            origin: LogicalPosition {
                                x: r.origin.x - acc.0,
                                y: r.origin.y - acc.1,
                            },
                            size: r.size,
                        };
                        let (o, nr) = (at(o, acc_old), at(nr, acc_new));
                        damage.extend(rect_minus(o, nr));
                        damage.extend(rect_minus(nr, o));
                        continue;
                    }
                }
            }
            if let (
                DisplayListItem::Rect {
                    bounds: ob,
                    color: oc,
                    border_radius: obr,
                },
                DisplayListItem::Rect {
                    bounds: nb,
                    color: nc,
                    border_radius: nbr,
                },
            ) = (old_item, new_item)
            {
                if refine && !dragged {
                    // A flat fill that moved or changed size: inside both
                    // the old and the new rect its pixels are the same
                    // colour as before, so only what one covers and the
                    // other does not changed. A pane whose top follows a
                    // growing ribbon damaged the whole window per frame.
                    // (A rect the layout pass moved by its blit's delta is
                    // the blit's, below.)
                    let blitted = hint.is_some_and(|h| items_equal_translated(old_item, new_item, h.delta));
                    // The same fill in the same box with other corners: only the squares at the
                    // corners can differ, as large as the larger of the two radii there (and a
                    // pixel for the edge of the curve).
                    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
                    if oc == nc
                        && obr != nbr
                        && !blitted
                        && near(ob.0.origin.x, nb.0.origin.x)
                        && near(ob.0.origin.y, nb.0.origin.y)
                        && near(ob.0.size.width, nb.0.size.width)
                        && near(ob.0.size.height, nb.0.size.height)
                    {
                        let (old_radii, new_radii) = (radii_of(obr), radii_of(nbr));
                        damage.extend(corner_squares(ob.0, acc_old, old_radii, new_radii));
                        if acc_old != acc_new {
                            damage.extend(corner_squares(nb.0, acc_new, old_radii, new_radii));
                        }
                        continue;
                    }
                    if oc == nc && obr == nbr && obr.is_zero() && !blitted {
                        let scrolled =
                            |r: &crate::solver3::display_list::WindowLogicalRect,
                             acc: (f32, f32)| LogicalRect {
                                origin: LogicalPosition {
                                    x: r.0.origin.x - acc.0,
                                    y: r.0.origin.y - acc.1,
                                },
                                size: r.0.size,
                            };
                        let o = scrolled(ob, acc_old);
                        let nr = scrolled(nb, acc_new);
                        damage.extend(rect_minus(o, nr));
                        damage.extend(rect_minus(nr, o));
                        continue;
                    }
                } else {
                    // plain damage below
                }
            }
            // A view whose box moved by the blit's delta and only changed
            // height, showing the same document at the same offset (its
            // content rides the box's top left): the blit moved what both of
            // its boxes show (the layout pass made that part a mover, or an
            // exception when it could not blit it), so only what one box shows
            // and the other does not changed. A list under a ribbon that opens
            // repainted its whole box per frame.
            if let (
                DisplayListItem::VirtualView {
                    child_dom_id: oc,
                    bounds: ob,
                    clip_rect: ocl,
                    content_offset: oo,
                },
                DisplayListItem::VirtualView {
                    child_dom_id: nc,
                    bounds: nb,
                    clip_rect: ncl,
                    content_offset: no,
                },
            ) = (old_item, new_item)
            {
                if let (true, Some(h)) = (refine && !dragged, hint) {
                    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
                    let moved = |o: &LogicalRect, n: &LogicalRect| {
                        near(o.origin.x + h.delta.0, n.origin.x)
                            && near(o.origin.y + h.delta.1, n.origin.y)
                            && near(o.size.width, n.size.width)
                    };
                    let shared = LogicalRect {
                        origin: ocl.0.origin,
                        size: LogicalSize {
                            width: ocl.0.size.width,
                            height: ocl.0.size.height.min(ncl.0.size.height),
                        },
                    };
                    let r = &h.region_old;
                    let inside = shared.origin.x >= r.origin.x - 0.5
                        && shared.origin.y >= r.origin.y - 0.5
                        && shared.origin.x + shared.size.width <= r.origin.x + r.size.width + 0.5
                        && shared.origin.y + shared.size.height <= r.origin.y + r.size.height + 0.5;
                    if oc == nc
                        && near(oo.x, no.x)
                        && near(oo.y, no.y)
                        && moved(&ob.0, &nb.0)
                        && moved(&ocl.0, &ncl.0)
                        && inside
                    {
                        let at = |r: LogicalRect, acc: (f32, f32)| LogicalRect {
                            origin: LogicalPosition {
                                x: r.origin.x - acc.0,
                                y: r.origin.y - acc.1,
                            },
                            size: r.size,
                        };
                        let old_moved = at(moved_by(ocl.0, (-h.delta.0, -h.delta.1)), acc_old);
                        let new_clip = at(ncl.0, acc_new);
                        damage.extend(rect_minus(old_moved, new_clip));
                        damage.extend(rect_minus(new_clip, old_moved));
                        let vr = at(shared, acc_old);
                        moved_union = Some(match moved_union {
                            None => vr,
                            Some(m) => union_rects(m, vr),
                        });
                        continue;
                    }
                }
            }
            // A2-cpu-29: a run under text shadows paints their halo past its ink, whether the
            // shadow changed or not (`render_text_shadow`: the ink moved by the offset, grown
            // by the blur and the spread). How far, for the old and for the new run; 0 for
            // anything but a run and for a run under no shadow. A run that changed under a
            // shadow that did not was damaged by its ink and the fringe alone: the halo of
            // the old run stayed where it was, the new one's was cut at the damage rect.
            let (old_halo, new_halo) = if shadows.is_empty()
                || !matches!(new_item, DisplayListItem::Text { .. })
            {
                (0.0, 0.0)
            } else {
                let (o, n) = shadows
                    .iter()
                    .fold((0.0_f32, 0.0_f32), |(o, n), shadow| (o.max(shadow.0), n.max(shadow.1)));
                (o + TEXT_SHADOW_DAMAGE_SLACK, n + TEXT_SHADOW_DAMAGE_SLACK)
            };
            // Round-3: a pure translation by the hint's delta, inside its
            // region, is a MOVE — the caller blits it; no damage here.
            // (With its halo inside the region: what the blit does not move is damaged.)
            if let Some(h) = hint {
                if let Some(ob) = old.visual_bounds_of(idx) {
                    let inside = ob.origin.x - old_halo >= h.region_old.origin.x - 0.5
                        && ob.origin.y - old_halo >= h.region_old.origin.y - 0.5
                        && ob.origin.x + ob.size.width + old_halo
                            <= h.region_old.origin.x + h.region_old.size.width + 0.5
                        && ob.origin.y + ob.size.height + old_halo
                            <= h.region_old.origin.y + h.region_old.size.height + 0.5;
                    if inside && items_equal_translated(old_item, new_item, h.delta) {
                        let vr = LogicalRect {
                            origin: LogicalPosition {
                                x: ob.origin.x - acc_old.0,
                                y: ob.origin.y - acc_old.1,
                            },
                            size: ob.size,
                        };
                        moved_union = Some(match moved_union {
                            None => vr,
                            Some(m) => union_rects(m, vr),
                        });
                        continue;
                    }
                }
            }
            if values.switches.blit_debug {
                eprintln!(
                    "[dldiff] mismatch {} old_bounds={:?}",
                    format!("{new_item:?}").split([' ', '{', '(']).next().unwrap_or("?"),
                    old_item.visual_bounds()
                );
            }
            // A scrollbar that differs in its thumb alone (it grew, shrank or moved with the
            // content): the thumb where it was and where it is. The track and the buttons are
            // the same pixels, and the repaint of the thumb's rect draws the bar under it.
            if refine && !dragged {
                if let (
                    DisplayListItem::ScrollBarStyled { info: old_info },
                    DisplayListItem::ScrollBarStyled { info: new_info },
                ) = (old_item, new_item)
                {
                    if let Some(pieces) = thumb_difference(old_info, new_info, values, acc_old, acc_new) {
                        damage.extend(pieces);
                        continue;
                    }
                }
            }
            // A run whose glyphs, font and colour are the old ones and whose clip is another (the
            // box it is painted under grew or shrank, a window that was resized): it paints the
            // same pixels wherever both clips let its ink through. `visual_bounds_of` is the ink
            // cut to the run's clip, so the pixels that changed lie in what the two boxes do not
            // share, with the fringe of the filter. The `line_box` is for pagination and is never
            // painted.
            if refine && !dragged && shadows.is_empty() && acc_old == acc_new {
                if let (
                    DisplayListItem::Text {
                        glyphs: old_glyphs,
                        font_hash: old_font,
                        font_size_px: old_size,
                        color: old_color,
                        ..
                    },
                    DisplayListItem::Text {
                        glyphs: new_glyphs,
                        font_hash: new_font,
                        font_size_px: new_size,
                        color: new_color,
                        ..
                    },
                ) = (old_item, new_item)
                {
                    let same_ink = old_font == new_font
                        && old_size.to_bits() == new_size.to_bits()
                        && old_color == new_color
                        && old_glyphs.len() == new_glyphs.len()
                        && old_glyphs.iter().zip(new_glyphs.iter()).all(|(a, b)| {
                            a.index == b.index && a.point.x == b.point.x && a.point.y == b.point.y
                        });
                    if let (true, Some(was), Some(is)) =
                        (same_ink, old.visual_bounds_of(idx), new.visual_bounds_of(idx))
                    {
                        let mut pieces = rect_minus(was, is);
                        pieces.extend(rect_minus(is, was));
                        for piece in pieces {
                            damage.push(LogicalRect {
                                origin: LogicalPosition {
                                    x: piece.origin.x - acc_new.0 - 2.0,
                                    y: piece.origin.y - acc_new.1 - 2.0,
                                },
                                size: LogicalSize {
                                    width: piece.size.width + 4.0,
                                    height: piece.size.height + 4.0,
                                },
                            });
                        }
                        continue;
                    }
                }
            }
            // A run whose glyphs are the old ones up to some place and from some place on (a
            // letter typed or deleted, a word replaced): the glyphs in between, where they were
            // and where they are, across the height of the run, and room on each side for the
            // ink that hangs past an advance and for the fringe of the neighbours.
            if refine && !dragged && shadows.is_empty() {
                if let (
                    DisplayListItem::Text {
                        glyphs: old_glyphs,
                        font_hash: old_font,
                        font_size_px: old_size,
                        color: old_color,
                        clip_rect: old_clip,
                        ..
                    },
                    DisplayListItem::Text {
                        glyphs: new_glyphs,
                        font_hash: new_font,
                        font_size_px: new_size,
                        color: new_color,
                        clip_rect: new_clip,
                        ..
                    },
                ) = (old_item, new_item)
                {
                    let alike = old_font == new_font
                        && old_size.to_bits() == new_size.to_bits()
                        && old_color == new_color
                        && old_clip == new_clip;
                    let shared = old_glyphs.len().min(new_glyphs.len());
                    let prefix = old_glyphs.iter().zip(new_glyphs.iter()).take_while(|(a, b)| a == b).count();
                    let suffix = old_glyphs
                        .iter()
                        .rev()
                        .zip(new_glyphs.iter().rev())
                        .take(shared - prefix)
                        .take_while(|(a, b)| a == b)
                        .count();
                    let (old_changed, new_changed) = (
                        &old_glyphs[prefix..old_glyphs.len() - suffix],
                        &new_glyphs[prefix..new_glyphs.len() - suffix],
                    );
                    if alike
                        && !(old_changed.is_empty() && new_changed.is_empty())
                        && old_glyphs.windows(2).all(|pair| pair[0].point.x <= pair[1].point.x)
                        && new_glyphs.windows(2).all(|pair| pair[0].point.x <= pair[1].point.x)
                    {
                        // Room for what hangs past the advance of a glyph (italics, an `f`
                        // over its neighbour) and for the fringe of the filter.
                        let room = (0.5 * *new_size).max(0.0) + 2.0;
                        // A glyph is placed by its pen position, and its advance is the next
                        // glyph's, so the changed glyphs reach from the first of them to the first
                        // glyph that is the same again, or to the end of the ink of the run when
                        // none is.
                        let band = |list: &DisplayList, glyphs: &[azul_core::ui_solver::GlyphInstance], acc: (f32, f32)| {
                            let ink = list.visual_bounds_of(idx)?;
                            let changed = &glyphs[prefix..glyphs.len() - suffix];
                            let ink_end = ink.origin.x + ink.size.width;
                            let from = changed.first()?.point.x;
                            let to = glyphs.get(glyphs.len() - suffix).map_or(ink_end, |next| next.point.x);
                            let x0 = (from - room).max(ink.origin.x - 1.0);
                            let x1 = (to + room).min(ink_end + 1.0);
                            (x1 > x0).then_some(LogicalRect {
                                origin: LogicalPosition { x: x0 - acc.0, y: ink.origin.y - 1.0 - acc.1 },
                                size: LogicalSize { width: x1 - x0, height: ink.size.height + 2.0 },
                            })
                        };
                        // Both ends or neither: a run whose columns cannot be read is damaged whole below.
                        let old_band = if old_changed.is_empty() { Some(None) } else { band(old, old_glyphs, acc_old).map(Some) };
                        let new_band = if new_changed.is_empty() { Some(None) } else { band(new, new_glyphs, acc_new).map(Some) };
                        if let (Some(old_band), Some(new_band)) = (old_band, new_band) {
                            damage.extend(old_band);
                            damage.extend(new_band);
                            continue;
                        }
                    }
                }
            }
            // LCD text ink hangs ~2/3 of a device pixel outside the run's
            // bounds on each side (the 5-tap FIR fringe). A MOVED run leaves
            // stale fringe one pixel outside old∪new unless the damage covers
            // it, and the repaint must CLEAR that pixel so the re-blend lands
            // on base, not on retained ink. 1 LOGICAL px covers the fringe
            // for every dpi ≥ 0.67 (0.67 × 1 px = the 2-stripe overhang).
            let fringe = if matches!(new_item, DisplayListItem::Text { .. }) {
                1.0
            } else {
                0.0
            };
            // By the fringe, or by the halo of the shadows the run is under (A2-cpu-29).
            let inflate = |r: LogicalRect, halo: f32| {
                let pad: f32 = if halo > fringe { halo } else { fringe };
                LogicalRect {
                    origin: LogicalPosition {
                        x: r.origin.x - pad,
                        y: r.origin.y - pad,
                    },
                    size: LogicalSize {
                        width: 2.0f32.mul_add(pad, r.size.width),
                        height: 2.0f32.mul_add(pad, r.size.height),
                    },
                }
            };
            if let Some(ob) = old.visual_bounds_of(idx) {
                damage.push(inflate(
                    LogicalRect {
                        origin: LogicalPosition {
                            x: ob.origin.x - acc_old.0,
                            y: ob.origin.y - acc_old.1,
                        },
                        size: ob.size,
                    },
                    old_halo,
                ));
            }
            // Where the blit dragged the old pixels of the item (see `dragged_to`).
            if let Some((ob, delta)) = dragged_to {
                damage.push(inflate(
                    LogicalRect {
                        origin: LogicalPosition {
                            x: ob.origin.x + delta.0 - acc_old.0,
                            y: ob.origin.y + delta.1 - acc_old.1,
                        },
                        size: ob.size,
                    },
                    old_halo,
                ));
            }
            if let Some(nb) = new.visual_bounds_of(idx) {
                damage.push(inflate(
                    LogicalRect {
                        origin: LogicalPosition {
                            x: nb.origin.x - acc_new.0,
                            y: nb.origin.y - acc_new.1,
                        },
                        size: nb.size,
                    },
                    new_halo,
                ));
            }
        }
    }
    if values.switches.blit_debug && damage.len() > traced {
        eprintln!("[dldiff] last item {traced_kind}: {:?}", &damage[traced..]);
    }
    if !map_through_frames(&mut damage, &mut mapped, &frames_old, &frames_new) {
        return diff_bailed(values, "a reference frame with perspective (the last item)");
    }

    // Coalesce overlapping rects
    cut_to_the_frame(&mut damage, values);
    coalesce_damage_rects(&mut damage);
    Some((damage, moved_union))
}

/// What of two scroll bars that differ in their thumb alone (it grew, shrank or moved with the
/// content) paints another picture: the thumb where it was and where it is, with the corner arcs
/// and the fringe of the edge that moved. The track and the buttons are the same pixels, and the
/// repaint of a thumb's rect draws the bar under it. In window coordinates, `acc_old` and `acc_new`
/// being what scrolls the bar in each list; `None` when the bars differ in more than the thumb.
fn thumb_difference(
    old_info: &crate::solver3::display_list::ScrollbarDrawInfo,
    new_info: &crate::solver3::display_list::ScrollbarDrawInfo,
    values: FrameValues<'_>,
    acc_old: (f32, f32),
    acc_new: (f32, f32),
) -> Option<Vec<LogicalRect>> {
    let mut thumb_alone = old_info.clone();
    thumb_alone.thumb_bounds = new_info.thumb_bounds;
    thumb_alone.thumb_initial_transform = new_info.thumb_initial_transform;
    if thumb_alone != *new_info {
        return None;
    }
    // The thumb is painted at its bounds moved by its live matrix, or by the one the list was
    // built with (`raster.rs`, the thumb arm).
    let painted = |info: &crate::solver3::display_list::ScrollbarDrawInfo,
                   matrix: azul_core::transform::ComputedTransform3D,
                   acc: (f32, f32)| {
        let t = info.thumb_bounds.inner();
        LogicalRect {
            origin: LogicalPosition {
                x: t.origin.x + matrix.m[3][0] - acc.0,
                y: t.origin.y + matrix.m[3][1] - acc.1,
            },
            size: t.size,
        }
    };
    let old_matrix = old_info
        .thumb_transform_key
        .map_or(old_info.thumb_initial_transform, |key| values.old_matrix(key.id, old_info.thumb_initial_transform));
    let new_matrix = new_info
        .thumb_transform_key
        .map_or(new_info.thumb_initial_transform, |key| values.new_matrix(key.id, new_info.thumb_initial_transform));
    // A thumb that grew or shrank by a few pixels changes its end, not the length of it.
    let (was, is) = (painted(old_info, old_matrix, acc_old), painted(new_info, new_matrix, acc_new));
    let reach = radii_of(&new_info.thumb_border_radius).iter().fold(0.0f32, |most, r| most.max(r.0).max(r.1)) + 2.0;
    let mut pieces = rect_minus(was, is);
    pieces.extend(rect_minus(is, was));
    Some(pieces.into_iter().map(|piece| grown_thumb_piece(piece, was, is, reach)).collect())
}

/// A strip of what two thumbs do not share, grown for the pixels around it that change too. Along
/// an axis the strip is a cut of, the arc of a corner ends `reach` from the edge that moved, and
/// the fringe of the edge itself is part of it. Across, where the strip spans the whole thumb,
/// its edges are the thumb's own and only their fringe of a pixel is.
fn grown_thumb_piece(piece: LogicalRect, was: LogicalRect, is: LogicalRect, reach: f32) -> LogicalRect {
    let cut_across_x = piece.size.width + 0.01 < was.size.width.max(is.size.width);
    let cut_across_y = piece.size.height + 0.01 < was.size.height.max(is.size.height);
    let gx = if cut_across_x { reach } else { 1.0 };
    let gy = if cut_across_y { reach } else { 1.0 };
    LogicalRect {
        origin: LogicalPosition { x: piece.origin.x - gx, y: piece.origin.y - gy },
        size: LogicalSize { width: piece.size.width + 2.0 * gx, height: piece.size.height + 2.0 * gy },
    }
}

/// Is `m` a move in the plane and nothing else: the identity, or only a translation?
#[allow(clippy::float_cmp)] // the matrix of a frame is compared with the identity it is built from
fn is_a_translation(m: &[[f32; 4]; 4]) -> bool {
    const REST: [[f32; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    (0..4).all(|r| (0..4).all(|c| (r == 3 && c < 3) || m[r][c] == REST[r][c]))
}

/// The corner radii of a rounded box as `(across, down)` per corner: top left, top right, bottom
/// left, bottom right.
const fn radii_of(r: &crate::solver3::display_list::BorderRadius) -> [(f32, f32); 4] {
    [
        (r.top_left, r.top_left),
        (r.top_right, r.top_right),
        (r.bottom_left, r.bottom_left),
        (r.bottom_right, r.bottom_right),
    ]
}

/// The radii of a border as [`radii_of`]: a percentage is of the width across and of the height
/// down, as the border is drawn.
fn style_radii_of(
    r: &azul_css::props::style::border_radius::StyleBorderRadius,
    bounds: LogicalRect,
) -> [(f32, f32); 4] {
    use azul_css::props::basic::pixel::DEFAULT_FONT_SIZE;
    let px = |v: &azul_css::props::basic::pixel::PixelValue| {
        (
            v.to_pixels_internal(bounds.size.width, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE),
            v.to_pixels_internal(bounds.size.height, DEFAULT_FONT_SIZE, DEFAULT_FONT_SIZE),
        )
    };
    [px(&r.top_left), px(&r.top_right), px(&r.bottom_left), px(&r.bottom_right)]
}

/// The squares at the four corners of the box `r` (moved by what scrolls it, `acc`): where the
/// pixels of a box differ when only its corners do. Each is as large as the larger of the
/// two radii of its corner, and two pixels more for the edge of the curve and the rounding of the
/// painter to whole device pixels.
fn corner_squares(
    r: LogicalRect,
    acc: (f32, f32),
    old: [(f32, f32); 4],
    new: [(f32, f32); 4],
) -> Vec<LogicalRect> {
    let r = LogicalRect {
        origin: LogicalPosition { x: r.origin.x - acc.0, y: r.origin.y - acc.1 },
        size: r.size,
    };
    let reach = |a: f32, b: f32| a.max(b).max(0.0) + 2.0;
    (0..4)
        .map(|corner| {
            let (right, bottom) = (corner % 2 == 1, corner >= 2);
            let width = reach(old[corner].0, new[corner].0).min(r.size.width);
            let height = reach(old[corner].1, new[corner].1).min(r.size.height);
            LogicalRect {
                origin: LogicalPosition {
                    x: if right { r.origin.x + r.size.width - width } else { r.origin.x },
                    y: if bottom { r.origin.y + r.size.height - height } else { r.origin.y },
                },
                size: LogicalSize { width, height },
            }
        })
        .collect()
}

/// Whether two borders or two clips are the same in everything but the radii of their corners.
fn only_the_corners_differ(old: &DisplayListItem, new: &DisplayListItem) -> bool {
    match (old, new) {
        (
            DisplayListItem::Border { border_radius: a, .. },
            DisplayListItem::Border { border_radius: b, .. },
        ) if a != b => {
            let mut rounded_alike = old.clone();
            if let DisplayListItem::Border { border_radius, .. } = &mut rounded_alike {
                *border_radius = *b;
            }
            rounded_alike.is_visually_equal(new)
        }
        (
            DisplayListItem::PushClip { border_radius: a, .. },
            DisplayListItem::PushClip { border_radius: b, .. },
        ) if a != b => {
            let mut rounded_alike = old.clone();
            if let DisplayListItem::PushClip { border_radius, .. } = &mut rounded_alike {
                *border_radius = *b;
            }
            rounded_alike.is_visually_equal(new)
        }
        _ => false,
    }
}

/// Whether every corner of a border is square.
fn radius_is_zero(r: &azul_css::props::style::border_radius::StyleBorderRadius) -> bool {
    [r.top_left, r.top_right, r.bottom_left, r.bottom_right]
        .iter()
        .all(|v| v.number.get().abs() < f32::EPSILON)
}

/// The bands a square border of `widths` paints around `bounds`: one per side
/// that has a width.
fn border_bands(
    bounds: LogicalRect,
    widths: &crate::solver3::display_list::StyleBorderWidths,
) -> Vec<LogicalRect> {
    let px = |w: Option<f32>| w.unwrap_or(0.0).max(0.0);
    let top = px(widths.top.as_ref().and_then(|v| v.get_property()).map(|x| x.inner.to_pixels_internal(0.0, 16.0, 16.0)));
    let right = px(widths.right.as_ref().and_then(|v| v.get_property()).map(|x| x.inner.to_pixels_internal(0.0, 16.0, 16.0)));
    let bottom = px(widths.bottom.as_ref().and_then(|v| v.get_property()).map(|x| x.inner.to_pixels_internal(0.0, 16.0, 16.0)));
    let left = px(widths.left.as_ref().and_then(|v| v.get_property()).map(|x| x.inner.to_pixels_internal(0.0, 16.0, 16.0)));
    let (x, y, w, h) = (bounds.origin.x, bounds.origin.y, bounds.size.width, bounds.size.height);
    let band = |x: f32, y: f32, w: f32, h: f32| {
        (w > 0.0 && h > 0.0).then(|| LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h)))
    };
    [
        band(x, y, w, top.min(h)),
        band(x, y + h - bottom.min(h), w, bottom.min(h)),
        band(x, y, left.min(w), h),
        band(x + w - right.min(w), y, right.min(w), h),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The axis along which a linear gradient's colour does NOT change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GradientAxis {
    /// The colour changes left to right only: constant down each column.
    Vertical,
    /// The colour changes top to bottom only: constant along each row.
    Horizontal,
}

/// [`GradientAxis`] of a gradient running along `direction`, `None` for a
/// diagonal one.
fn gradient_constant_axis(direction: &azul_css::props::basic::Direction) -> Option<GradientAxis> {
    use azul_css::props::basic::{Direction, DirectionCorner as C};
    match direction {
        Direction::Angle(a) => {
            let d = a.to_degrees();
            let near = |t: f32| (d - t).abs() < 0.01;
            if near(90.0) || near(270.0) {
                Some(GradientAxis::Vertical)
            } else if near(0.0) || near(180.0) {
                Some(GradientAxis::Horizontal)
            } else {
                None
            }
        }
        Direction::FromTo(c) => match (&c.dir_from, &c.dir_to) {
            (C::Left, C::Right) | (C::Right, C::Left) => Some(GradientAxis::Vertical),
            (C::Top, C::Bottom) | (C::Bottom, C::Top) => Some(GradientAxis::Horizontal),
            _ => None,
        },
    }
}

/// What of `a` lies outside `b`: up to four rects (the bands above and
/// below `b`, then the parts left and right of it between them).
fn rect_minus(a: LogicalRect, b: LogicalRect) -> Vec<LogicalRect> {
    let (ax0, ay0) = (a.origin.x, a.origin.y);
    let (ax1, ay1) = (ax0 + a.size.width, ay0 + a.size.height);
    let (bx0, by0) = (b.origin.x, b.origin.y);
    let (bx1, by1) = (bx0 + b.size.width, by0 + b.size.height);
    let r = |x0: f32, y0: f32, x1: f32, y1: f32| {
        (x1 - x0 > 0.01 && y1 - y0 > 0.01).then(|| {
            LogicalRect::new(LogicalPosition::new(x0, y0), LogicalSize::new(x1 - x0, y1 - y0))
        })
    };
    if bx1 <= ax0 || ax1 <= bx0 || by1 <= ay0 || ay1 <= by0 {
        return r(ax0, ay0, ax1, ay1).into_iter().collect();
    }
    let (my0, my1) = (ay0.max(by0), ay1.min(by1));
    [
        r(ax0, ay0, ax1, by0),
        r(ax0, by1, ax1, ay1),
        r(ax0, my0, bx0, my1),
        r(bx1, my0, ax1, my1),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn union_rects(a: LogicalRect, b: LogicalRect) -> LogicalRect {
    let x0 = a.origin.x.min(b.origin.x);
    let y0 = a.origin.y.min(b.origin.y);
    let x1 = (a.origin.x + a.size.width).max(b.origin.x + b.size.width);
    let y1 = (a.origin.y + a.size.height).max(b.origin.y + b.size.height);
    LogicalRect {
        origin: LogicalPosition { x: x0, y: y0 },
        size: LogicalSize {
            width: x1 - x0,
            height: y1 - y0,
        },
    }
}

/// Is `new` exactly `old` translated by `delta`? Uses `translate_item` on a
/// clone + `is_visually_equal` — runs ONLY for mismatching pairs inside the
/// hint region (the steady-state pair equals and never reaches this).
#[must_use]
pub fn items_equal_translated(
    old: &DisplayListItem,
    new: &DisplayListItem,
    delta: (f32, f32),
) -> bool {
    use crate::solver3::display_list::translate_item;
    let translated = translate_item(
        old.clone(),
        LogicalPosition {
            x: delta.0,
            y: delta.1,
        },
    );
    translated.is_visually_equal(new)
}

/// Are two display lists visually identical?
///
/// (same length, same item
/// discriminants, every item `is_visually_equal`). Cheaper proxy than a
/// structural hash, reusing the same per-item comparison the damage diff uses.
#[must_use]
pub fn display_lists_visually_equal(a: &DisplayList, b: &DisplayList) -> bool {
    if a.items.len() != b.items.len() {
        return false;
    }
    a.items.iter().zip(b.items.iter()).all(|(x, y)| {
        std::mem::discriminant(x) == std::mem::discriminant(y) && x.is_visually_equal(y)
    })
}

/// Damage rects for `VirtualView` child DOMs whose content changed since the
/// previous frame.
///
/// The parent display list only carries a `VirtualView { child_dom_id, bounds }`
/// item that stays byte-identical when the *child* DOM re-renders (e.g. a
/// `MapWidget` tile arriving on a worker thread and re-invoking the `VirtualView`
/// in place). So `compute_display_list_damage` — which only diffs the parent —
/// reports "nothing changed", and `render_frame` would skip the frame, freezing
/// the child content. This compares each `VirtualView`'s child DL against the
/// previous frame's and returns the on-screen rects of what differs, so the
/// caller can damage exactly those regions.
///
/// `current` / `previous` are keyed by the child `DomId` (the non-root entries
/// of `layout_results`). A child that is newly present or newly absent counts
/// as changed.
///
/// `scroll_offsets` are the offsets this frame PAINTS with (`scroll_id` →
/// offset). A `VirtualView` item inside a scroll frame carries its CONTENT
/// position, and the rasteriser draws it at that position minus the
/// accumulated offset of the frames around it. The damage has to land there
/// too: at the content position, a view in a scrolled box was damaged a scroll
/// offset below where it is shown, so an in-place re-render (a video frame, a
/// map tile) repainted pixels nowhere near it and the view froze on screen.
///
/// This is [`compute_virtual_view_damage_live`] with the lists' own matrices.
#[must_use]
pub fn compute_virtual_view_damage(
    parent: &DisplayList,
    current: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    previous: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    scroll_offsets: &ScrollOffsetMap,
) -> Vec<LogicalRect> {
    compute_virtual_view_damage_live(
        parent,
        current,
        previous,
        scroll_offsets,
        scroll_offsets,
        FrameValues::default(),
    )
}

/// [`compute_virtual_view_damage`] with the offsets of the frame before and of this one, and
/// the live matrices of the reference frames in both ([`FrameValues`]) - what the CPU
/// backends call.
///
/// What changed inside a view is found in the view's own list (0-relative: the rasteriser
/// draws it at the item's `bounds.origin + content_offset` in the space of the list around
/// it, `raster.rs`, the `VirtualView` arm) and has to reach the screen the way the pixels do:
///
/// - the diff of the two child lists is the parent's own diff, under the same offsets and
///   matrices: a change inside a scroll box of the view, or under an animated frame of the
///   view, is damaged where that frame paints it;
/// - the rect is moved to the view's content (`origin + content_offset`: the offset is `window
///   origin - scroll offset`, so a view scrolled down by 300 px carries -300 and shows what
///   is 300 px further down), cut to the view's box, and goes on through the scroll frames and
///   reference frames around the item ([`ScrollStack`], with this frame's live matrices);
/// - a view inside a view is walked the same way, through both boxes.
///
/// A change that cannot be placed (a matrix with perspective) damages everything; a child the
/// diff cannot pair damages the view's whole box.
#[must_use]
pub fn compute_virtual_view_damage_live(
    parent: &DisplayList,
    current: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    previous: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
    values: FrameValues<'_>,
) -> Vec<LogicalRect> {
    view_damage_in_list(parent, current, previous, old_offsets, new_offsets, values, 0)
}

/// [`compute_virtual_view_damage_live`] of one list: the rects of the views in it, in the
/// space the list is painted in.
fn view_damage_in_list(
    list: &DisplayList,
    current: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    previous: &std::collections::BTreeMap<azul_core::dom::DomId, std::sync::Arc<DisplayList>>,
    old_offsets: &ScrollOffsetMap,
    new_offsets: &ScrollOffsetMap,
    values: FrameValues<'_>,
    depth: usize,
) -> Vec<LogicalRect> {
    let mut damage = Vec::new();
    // Nothing after the list's last view can add damage here, and a list with no view
    // (a map's own list of 17,495 items, asked every frame for the views inside it) none
    // at all: the walk below only keeps the frames around the views.
    let Some(&last_view) = list.frame_index().views().last() else {
        return damage;
    };
    // The frames around the current item, this frame's: a view is painted through them.
    let mut stack = match values.new {
        Some(live) => ScrollStack::with_transforms(new_offsets, live),
        None => ScrollStack::new(new_offsets),
    };
    for item in list.items.iter().take(last_view + 1) {
        if let DisplayListItem::VirtualView {
            child_dom_id,
            bounds,
            content_offset,
            ..
        } = item
        {
            let view_box = *bounds.inner();
            // Where the view is PAINTED this frame, for the changes that cannot be pinned
            // down: the box through the frames around it.
            let whole = stack.on_screen(view_box).unwrap_or(UNBOUNDED);
            // A rect of the child's painted space on screen: the child is drawn from
            // `origin + content_offset`, cut to the view's box, through the frames around.
            let lift = |r: LogicalRect| -> Option<LogicalRect> {
                let in_list = LogicalRect {
                    origin: LogicalPosition {
                        x: r.origin.x + view_box.origin.x + content_offset.x,
                        y: r.origin.y + view_box.origin.y + content_offset.y,
                    },
                    size: r.size,
                };
                let shown = intersect_logical_rects(in_list, view_box);
                // Scrolled out of sight: behind the view's clip, so those pixels are a
                // neighbour's, not ours.
                if shown.size.width <= 0.0 || shown.size.height <= 0.0 {
                    return None;
                }
                Some(stack.on_screen(shown).unwrap_or(UNBOUNDED))
            };
            match (current.get(child_dom_id), previous.get(child_dom_id)) {
                (Some(c), Some(p)) => {
                    // Same Arc → definitely unchanged (cheap fast-path).
                    if !(std::sync::Arc::ptr_eq(c, p) || display_lists_visually_equal(c, p)) {
                        // SOMETHING changed - but WHAT. Damaging the whole view here is what
                        // made a blinking caret cost a full-window re-raster plus a
                        // full-window blit: AzWriter's document body is a VirtualView, the
                        // caret lives in its child DOM, and every 1200 ms tick reported
                        // `render=30ms blit=15ms` on an otherwise idle X11/CPU window. The
                        // parent list has had an item diff all along; the child never got
                        // one.
                        match compute_display_list_damage_live(
                            p,
                            c,
                            old_offsets,
                            new_offsets,
                            None,
                            values,
                        ) {
                            // The diff paired every item and found the ones that moved:
                            // repaint exactly those.
                            Some((rects, _)) if !rects.is_empty() => {
                                damage.extend(rects.into_iter().filter_map(&lift));
                            }
                            // The two answers disagree (visually different, but the diff
                            // found nothing to repaint) or the diff gave up on a structural
                            // change. Precision is an optimisation; correctness is not, so
                            // fall back to the whole view.
                            _ => damage.push(whole),
                        }
                    }
                    // The views inside this one render in place on their own: a tile of a
                    // map inside a page, a video inside a card.
                    if depth < MAX_VIEW_DEPTH {
                        let inner = view_damage_in_list(
                            c,
                            current,
                            previous,
                            old_offsets,
                            new_offsets,
                            values,
                            depth + 1,
                        );
                        damage.extend(inner.into_iter().filter_map(&lift));
                    }
                }
                // Appeared or disappeared this frame - nothing to diff against.
                (Some(_), None) | (None, Some(_)) => damage.push(whole),
                (None, None) => {}
            }
        }
        stack.step(item);
    }
    damage
}

/// More damage rects than this are first gathered into a coarse grid
/// ([`gather_damage_into_grid`]). Up to here [`coalesce_damage_rects`] is exactly its merge
/// rule; past it the rule's pair tests are the cost (2,000 scattered rects: 2 million tests
/// per pass and 2,000 rects left, each a pass of the painter over the list), and where every
/// label of a map changed the precision is worth nothing.
const MAX_COALESCE_RECTS: usize = 256;

/// The most area, logical px², that merging two damage rects may add to the repaint: what the
/// bounding box of the pair covers and neither rect does. Half the smaller rect is the rule, and
/// for two big rects that is a lot: the two pieces of an L, the new rect of a window that grew
/// less the old one, have a notch the size of the old window, which is half of the smaller piece
/// when the window grew to three times its width. Merged, the L was the whole new window. 16,384
/// is 128 x 128: a merge worth a pass of the painter less.
const MAX_COALESCE_WASTE: f32 = 16_384.0;

/// The grid of [`gather_damage_into_grid`]: this many cells each way over the box around
/// all the rects.
const COALESCE_GRID: usize = 8;

/// `rects` reduced to at most `MAX_COALESCE_RECTS + COALESCE_GRID^2`, every rect still
/// covered: the box around all of them is cut into `COALESCE_GRID` x `COALESCE_GRID` cells,
/// and the rects smaller than a cell both ways become one rect per cell, the box around
/// those whose centre is in it. The larger ones stay as they are - unless there are more than
/// `MAX_COALESCE_RECTS` of those too, which then cover the box between them: the box itself.
fn gather_damage_into_grid(rects: &mut Vec<LogicalRect>) {
    let Some(first) = rects.first().copied() else {
        return;
    };
    let bound = rects.iter().skip(1).fold(first, |a, r| union_rect(&a, r));
    let (cell_w, cell_h) = (
        bound.size.width / COALESCE_GRID as f32,
        bound.size.height / COALESCE_GRID as f32,
    );
    if !(cell_w > 0.0 && cell_h > 0.0) {
        *rects = vec![bound];
        return;
    }
    let mut cells: Vec<Option<LogicalRect>> = vec![None; COALESCE_GRID * COALESCE_GRID];
    let mut large: Vec<LogicalRect> = Vec::new();
    for r in rects.drain(..) {
        if r.size.width > cell_w || r.size.height > cell_h {
            large.push(r);
            continue;
        }
        // The cell of the rect's centre (a NaN or a centre past the box lands in an edge
        // cell: `as usize` saturates).
        let column = (((r.origin.x + r.size.width * 0.5 - bound.origin.x) / cell_w) as usize)
            .min(COALESCE_GRID - 1);
        let row = (((r.origin.y + r.size.height * 0.5 - bound.origin.y) / cell_h) as usize)
            .min(COALESCE_GRID - 1);
        let cell = &mut cells[row * COALESCE_GRID + column];
        *cell = Some(cell.map_or(r, |c| union_rect(&c, &r)));
    }
    if large.len() > MAX_COALESCE_RECTS {
        rects.push(bound);
        return;
    }
    rects.extend(large);
    rects.extend(cells.into_iter().flatten());
}

/// Merge overlapping or adjacent damage rects to reduce overdraw.
///
/// Two rects within 8 logical px of each other merge when their bounding box
/// adds little that neither covers: at most half the smaller rect plus a few
/// pixels, and never more than [`MAX_COALESCE_WASTE`]. Two pieces of one row, a run and its fringe, a strip and the box it
/// borders merge; a pane and a thin strip beside it do not. A bound relative
/// to the two areas together let a big rect grow by half again with every
/// merge, and a frame's many small rects then chained a side pane, the bar
/// above it and the list beside it into the whole window. The same bound
/// keeps two perpendicular strips that meet at a corner apart.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma;
                                   // keep explicit a*b+c
pub fn coalesce_damage_rects(rects: &mut Vec<LogicalRect>) {
    if rects.len() <= 1 {
        return;
    }
    // The merge below tests every pair, again after every pass that merged something, and
    // every rect it leaves is one more pass of the painter over the list.
    if rects.len() > MAX_COALESCE_RECTS {
        gather_damage_into_grid(rects);
    }
    let area = |r: &LogicalRect| (r.size.width.max(0.0) * r.size.height.max(0.0)).max(0.0);
    let mut changed = true;
    while changed {
        changed = false;
        let mut i = 0;
        while i < rects.len() {
            let mut j = i + 1;
            while j < rects.len() {
                if rects_overlap_or_adjacent(&rects[i], &rects[j], 8.0) {
                    let union = union_rect(&rects[i], &rects[j]);
                    let (area_i, area_j) = (area(&rects[i]), area(&rects[j]));
                    let both = intersect_logical_rects(rects[i], rects[j]);
                    let covered = area_i + area_j - area(&both);
                    let added = area(&union) - covered;
                    if added <= (0.5 * area_i.min(area_j) + 64.0).min(MAX_COALESCE_WASTE) {
                        rects[i] = union;
                        rects.swap_remove(j);
                        changed = true;
                    } else {
                        j += 1;
                    }
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
    }
}

#[must_use]
pub fn rects_overlap_or_adjacent(a: &LogicalRect, b: &LogicalRect, gap: f32) -> bool {
    a.origin.x - gap <= b.origin.x + b.size.width
        && b.origin.x - gap <= a.origin.x + a.size.width
        && a.origin.y - gap <= b.origin.y + b.size.height
        && b.origin.y - gap <= a.origin.y + a.size.height
}

/// Compute damage rects for a grow-only window resize.
/// Returns the right strip and bottom strip that need rendering.
#[must_use]
pub fn compute_resize_damage(
    old_width: f32,
    old_height: f32,
    new_width: f32,
    new_height: f32,
) -> Vec<LogicalRect> {
    let mut rects = Vec::new();
    if new_width > old_width {
        rects.push(LogicalRect {
            origin: LogicalPosition {
                x: old_width,
                y: 0.0,
            },
            size: LogicalSize {
                width: new_width - old_width,
                height: new_height,
            },
        });
    }
    if new_height > old_height {
        rects.push(LogicalRect {
            origin: LogicalPosition {
                x: 0.0,
                y: old_height,
            },
            size: LogicalSize {
                width: old_width.min(new_width),
                height: new_height - old_height,
            },
        });
    }
    rects
}

/// Cut damage rects to the frame, `0..width` by `0..height` logical px: a rect (or the part of one)
/// outside it names pixels the frame does not have, and a rect with no pixel inside it is no damage.
///
/// A window that shrinks damages the OLD bounds of the boxes it narrowed, and those lie past the
/// new edge (the strip a box lost). The rasteriser clamps every rect to its buffer, so the pixels it
/// wrote were always inside; the damage a frame REPORTS has to name the same pixels. Reported
/// whole, a 300 px wide strip past a 500 px edge was damage "painted" that no pixel of the frame
/// held, and it lay outside the rects the frame presented (`present ⊇ paint`, which
/// `FrameReport` documents).
pub fn clip_damage_to_frame(rects: &mut Vec<LogicalRect>, width: f32, height: f32) {
    let frame = LogicalRect {
        origin: LogicalPosition { x: 0.0, y: 0.0 },
        size: LogicalSize { width, height },
    };
    rects.retain_mut(|rect| {
        let inside = intersect_logical_rects(*rect, frame);
        *rect = inside;
        inside.size.width > 0.0 && inside.size.height > 0.0
    });
}

/// Compare a rectangular sub-region of two pixmaps pixel-by-pixel.
/// Returns the number of pixels that differ by more than `threshold` per channel.
#[allow(clippy::cast_possible_truncation)] // bounded pixel/coord/colour/glyph cast
#[allow(clippy::many_single_char_names)] // domain-standard coordinate/geometry/short-lived names
#[must_use]
pub fn compare_region(
    a: &AzulPixmap,
    b: &AzulPixmap,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    threshold: u8,
) -> usize {
    let mut diff_count = 0;
    for row in y..(y + h).min(a.height).min(b.height) {
        for col in x..(x + w).min(a.width).min(b.width) {
            let ai = (row * a.width + col) as usize * 4;
            let bi = (row * b.width + col) as usize * 4;
            if ai + 3 >= a.data.len() || bi + 3 >= b.data.len() {
                continue;
            }
            let dr = (i16::from(a.data[ai]) - i16::from(b.data[bi])).unsigned_abs() as u8;
            let dg = (i16::from(a.data[ai + 1]) - i16::from(b.data[bi + 1])).unsigned_abs() as u8;
            let db = (i16::from(a.data[ai + 2]) - i16::from(b.data[bi + 2])).unsigned_abs() as u8;
            if dr > threshold || dg > threshold || db > threshold {
                diff_count += 1;
            }
        }
    }
    diff_count
}

/// Layout-driven layer offsets snap to whole device pixels so layers take the integer blit instead of being resampled.
#[inline]
/// `rect` grown outward to whole device pixels: the box of pixels a surface
/// for it covers, as the rasterizer's reference-frame surface covers it, so
/// both resample a turned frame on the same pixel grid.
fn device_pixel_box(rect: LogicalRect, dpi_factor: f32) -> LogicalRect {
    let dpi = dpi_factor.max(f32::EPSILON);
    let x0 = (rect.origin.x * dpi).floor() / dpi;
    let y0 = (rect.origin.y * dpi).floor() / dpi;
    let x1 = ((rect.origin.x + rect.size.width) * dpi).ceil() / dpi;
    let y1 = ((rect.origin.y + rect.size.height) * dpi).ceil() / dpi;
    LogicalRect::new(LogicalPosition::new(x0, y0), LogicalSize::new(x1 - x0, y1 - y0))
}

fn layout_offset_device_px(logical: f32, dpi: f64) -> f64 {
    (f64::from(logical) * dpi).round()
}

// ============================================================================
// scroll_shift_region — unit tests (#14 single-axis, #16 diagonal pan)
// ============================================================================

#[cfg(test)]
mod layer_size_is_never_an_allocation_bomb {
    use azul_core::geom::LogicalSize;

    use super::*;

    fn sz(w: f32, h: f32) -> LogicalSize {
        LogicalSize::new(w, h)
    }

    #[test]
    fn an_infinite_size_is_not_a_size() {
        // `as u32` saturates, so this used to be u32::MAX — and the caller then
        // asked for u32::MAX * height * 4 bytes.
        assert_eq!(layer_pixel_size(sz(f32::INFINITY, 27.0), 2.0, None, &mut false), (0, 0));
        assert_eq!(
            layer_pixel_size(sz(100.0, f32::INFINITY), 2.0, None, &mut false),
            (0, 0)
        );
        assert_eq!(layer_pixel_size(sz(f32::NAN, 27.0), 2.0, None, &mut false), (0, 0));
        assert_eq!(layer_pixel_size(sz(100.0, 27.0), f32::NAN, None, &mut false), (0, 0));
    }

    #[test]
    fn a_finite_but_absurd_size_is_clamped_rather_than_saturated() {
        // Finite overflow is the same bomb with an extra step: 1e30 * 2 still
        // saturates the cast.
        assert_eq!(
            layer_pixel_size(sz(1e30, 27.0), 2.0, None, &mut false),
            (MAX_LAYER_DIM, 54),
        );
    }

    #[test]
    fn a_non_positive_extent_is_zero_not_a_wrapped_huge_number() {
        // `-5.0 as u32` is 0 today, but only because the cast saturates at the
        // bottom too — state it, so a future refactor cannot turn it negative.
        assert_eq!(layer_pixel_size(sz(-5.0, 27.0), 2.0, None, &mut false), (0, 54));
        assert_eq!(layer_pixel_size(sz(0.0, 0.0), 2.0, None, &mut false), (0, 0));
    }

    #[test]
    fn ordinary_sizes_are_unchanged_by_the_guard() {
        // The guard must be invisible to every layout that was already fine,
        // rounding up exactly as the old cast did.
        assert_eq!(layer_pixel_size(sz(1000.0, 730.0), 2.0, None, &mut false), (2000, 1460));
        assert_eq!(layer_pixel_size(sz(27.5, 13.5), 2.0, None, &mut false), (55, 27));
        assert_eq!(layer_pixel_size(sz(1.0, 1.0), 1.0, None, &mut false), (1, 1));
    }
}

#[cfg(test)]
mod translate_hint_contract {
    use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};

    use super::*;
    use crate::solver3::display_list::PatchMoveSummary;

    fn mv(dx: f32, dy: f32) -> PatchMoveSummary {
        let r = LogicalRect::new(
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(100.0, 100.0),
        );
        PatchMoveSummary {
            dominant_delta: LogicalPosition::new(dx, dy),
            mover_rects_old: vec![r],
            moved_region_old: r,
            exceptions: Vec::new(),
            rider_rects_new: Vec::new(),
        }
    }

    /// Movers that lie wholly inside an exception carry no pixel the exception does not paint
    /// again: the blit is refused, and the items are damaged as they are. A mover beside the
    /// exception keeps it.
    #[test]
    fn a_blit_whose_movers_lie_inside_an_exception_is_refused() {
        let mover = LogicalRect::new(LogicalPosition::new(0.0, 0.0), LogicalSize::new(100.0, 100.0));
        let around = LogicalRect::new(LogicalPosition::new(0.0, 0.0), LogicalSize::new(100.0, 124.0));
        let beside = LogicalRect::new(LogicalPosition::new(200.0, 0.0), LogicalSize::new(50.0, 50.0));
        let mut covered = mv(0.0, 12.0);
        covered.exceptions = vec![around];
        assert!(translate_hint_for_patch(Some(&covered), 1.0, true, false, false).is_none());
        let mut apart = mv(0.0, 12.0);
        apart.exceptions = vec![beside];
        assert!(translate_hint_for_patch(Some(&apart), 1.0, true, false, false).is_some());
        // One mover inside the exception, another outside it: the second is carried.
        let mut mixed = mv(0.0, 12.0);
        mixed.mover_rects_old = vec![mover, beside];
        mixed.exceptions = vec![around];
        assert!(translate_hint_for_patch(Some(&mixed), 1.0, true, false, false).is_some());
    }

    /// A fractional physical delta must NOT blit: it would change every
    /// subpixel phase, so the frame has to re-render.
    #[test]
    fn a_fractional_delta_is_not_blittable() {
        assert!(translate_hint_for_patch(Some(&mv(0.0, 10.5)), 1.0, true, false, false).is_none());
        // ... but the SAME logical delta at 2x dpi is integral in physical px.
        assert!(translate_hint_for_patch(Some(&mv(0.0, 10.5)), 2.0, true, false, false).is_some());
    }

    /// A sub-pixel move is not a move.
    #[test]
    fn a_delta_that_moves_no_physical_pixel_is_not_blittable() {
        assert!(translate_hint_for_patch(Some(&mv(0.0, 0.0)), 1.0, true, false, false).is_none());
    }

    /// The two guards that make a blit safe at all.
    #[test]
    fn an_untrustworthy_previous_frame_or_a_second_shift_is_refused() {
        assert!(translate_hint_for_patch(Some(&mv(0.0, 12.0)), 1.0, true, false, false).is_some());
        // previous frame cannot be reused -> no source pixels to blit
        assert!(translate_hint_for_patch(Some(&mv(0.0, 12.0)), 1.0, false, false, false).is_none());
        // this display list was already shifted -> shifting twice doubles it
        assert!(translate_hint_for_patch(Some(&mv(0.0, 12.0)), 1.0, true, true, false).is_none());
    }

    /// No patch, no hint.
    #[test]
    fn no_patch_move_means_no_hint() {
        assert!(translate_hint_for_patch(None, 1.0, true, false, false).is_none());
        // Content-space movers are only valid at zero scroll: any active
        // offset must kill the blit (the memmove would garble scrolled
        // content) and fall back to plain damage.
        assert!(translate_hint_for_patch(Some(&mv(0.0, 12.0)), 1.0, true, false, true).is_none());
    }
}

/// The skip condition both presenters share (`FrameChanges::is_idle`).
#[cfg(test)]
mod idle_frame_contract {
    use super::*;

    /// A frame with nothing to do. A fixture of this module: production code
    /// fills every field itself, there is no `Default` to fall back on.
    const NOTHING: FrameChanges = FrameChanges {
        items: false,
        view_shifts: false,
        resized: false,
        resize_damage: false,
        scrolled: false,
        view_content: false,
        gpu_values: false,
        zombies: false,
        layout_move: false,
    };

    /// A frame nothing happened in is the one that is skipped.
    #[test]
    fn a_frame_with_nothing_to_do_is_idle() {
        assert!(NOTHING.is_idle());
    }

    /// b3_27 / b3_38 / b3_40 (the harness gap of the third `gen-e2e` batch): a
    /// layout MOVE whose damage list is empty is not an idle frame. The item
    /// diff counts a box translated by the layout pass's delta as moved, not as
    /// damaged, so `justify-content: space-between` on two flex items leaves an
    /// empty damage list and a moved union - and the pixels travel only in
    /// `execute_translate_blit`, which a skipped frame never reaches. The e2e
    /// twin skipped it; the shells did not.
    #[test]
    fn b3_27_a_layout_move_with_empty_damage_is_not_idle() {
        let moved = FrameChanges {
            layout_move: true,
            ..NOTHING
        };
        assert!(!moved.is_idle());
    }

    /// Each thing that can happen to a frame keeps it from being skipped, alone.
    /// The destructuring names every field of the struct: a field added without a
    /// row here does not compile.
    #[test]
    fn each_change_alone_keeps_a_frame_from_being_skipped() {
        let FrameChanges {
            items: _,
            view_shifts: _,
            resized: _,
            resize_damage: _,
            scrolled: _,
            view_content: _,
            gpu_values: _,
            zombies: _,
            layout_move: _,
        } = NOTHING;
        let each: [(&str, fn(&mut FrameChanges)); 9] = [
            ("items", |c| c.items = true),
            ("view_shifts", |c| c.view_shifts = true),
            ("resized", |c| c.resized = true),
            ("resize_damage", |c| c.resize_damage = true),
            ("scrolled", |c| c.scrolled = true),
            ("view_content", |c| c.view_content = true),
            ("gpu_values", |c| c.gpu_values = true),
            ("zombies", |c| c.zombies = true),
            ("layout_move", |c| c.layout_move = true),
        ];
        for (what, pending) in each {
            let mut changes = NOTHING;
            pending(&mut changes);
            assert!(
                !changes.is_idle(),
                "a frame with `{what}` pending was skipped"
            );
        }
    }
}

#[cfg(test)]
mod scroll_shift_tests {
    use azul_core::geom::{LogicalPosition, LogicalRect, LogicalSize};

    use super::*;

    /// Pixmap where every pixel encodes its own coords: R = x&0xFF, G = y&0xFF.
    /// After a shift, a pixel's (R,G) tells you which source pixel landed there,
    /// so we can assert the move is an exact translation.
    #[allow(clippy::many_single_char_names)] // domain-standard coordinate/geometry/short-lived
                                             // names
    fn xy_pixmap(w: u32, h: u32) -> AzulPixmap {
        let mut p = AzulPixmap::new(w, h).unwrap();
        let d = p.data_mut();
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                d[i] = (x & 0xFF) as u8;
                d[i + 1] = (y & 0xFF) as u8;
                d[i + 2] = 0;
                d[i + 3] = 255;
            }
        }
        p
    }
    #[allow(clippy::many_single_char_names)] // domain-standard coordinate/geometry/short-lived
                                             // names
    fn at(p: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
        let w = p.width();
        let d = p.data();
        let i = ((y * w + x) * 4) as usize;
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    }
    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition::new(x, y),
            size: LogicalSize::new(w, h),
        }
    }

    /// A pixmap whose R and B differ everywhere, in POOL byte order (what a
    /// committed ARGB8888 slot holds).
    fn pool_order_pattern(w: u32, h: u32) -> AzulPixmap {
        let mut p = AzulPixmap::new(w, h).unwrap();
        let d = p.data_mut();
        for y in 0..h as usize {
            for x in 0..w as usize {
                let o = (y * w as usize + x) * 4;
                d[o] = (200 - x) as u8; // B (pool order)
                d[o + 1] = (100 + y) as u8; // G
                d[o + 2] = (10 + x) as u8; // R
                d[o + 3] = 255;
            }
        }
        p
    }

    /// THE POOL-ORDER LAW: on a target in pool byte order (B,G,R,A), a move
    /// plus the caller's conversion of what it moved plus the commit swizzle
    /// must leave the moved pixels byte-identical to a PLAIN byte move - a
    /// move never recolours. The MOVERS do not convert; the caller converts
    /// the UNION of everything it moved, exactly once.
    #[test]
    fn a_move_plus_the_callers_conversion_is_a_pure_byte_move() {
        let (w, h) = (32u32, 32u32);
        let clip = rect(0.0, 0.0, 32.0, 32.0);
        let mut slot = pool_order_pattern(w, h);
        let mut reference = pool_order_pattern(w, h);
        let ref_strips =
            scroll_shift_region_exact(&mut reference, &clip, (0.0, 8.0), (0.0, 8.0), 1.0);
        let strips = scroll_shift_region_exact(&mut slot, &clip, (0.0, 8.0), (0.0, 8.0), 1.0);
        assert_eq!(strips, ref_strips);
        // The caller converts what it moved, then the commit swizzle converts
        // the presented clip back.
        let moved = logical_rects_to_buffer(&[clip], 1.0, w, h);
        swap_rb_in_rects(slot.data_mut(), w as usize * 4, h as usize, &moved);
        swap_rb_in_rects(slot.data_mut(), w as usize * 4, h as usize, &moved);
        assert_eq!(
            slot.data(),
            reference.data(),
            "a moved pixel must reach the glass with the bytes a plain move gives it"
        );
    }

    /// TWO OVERLAPPING MOVES in one frame (nested scrollers scrolling
    /// together, a layout blit crossing a scroll clip). Converting per move
    /// swaps the overlap twice - i.e. not at all - and paints it with R and B
    /// swapped; converting the UNION once is correct. The second half is the
    /// negative control: it fails if the law is read the other way.
    #[test]
    fn overlapping_moves_are_converted_once_not_once_per_move() {
        let (w, h) = (32u32, 32u32);
        let a = rect(0.0, 0.0, 32.0, 20.0);
        let b = rect(0.0, 12.0, 32.0, 20.0); // overlaps rows 12..20
        let mut slot = pool_order_pattern(w, h);
        let mut reference = pool_order_pattern(w, h);
        for clip in [a, b] {
            scroll_shift_region_exact(&mut slot, &clip, (0.0, 4.0), (0.0, 4.0), 1.0);
            scroll_shift_region_exact(&mut reference, &clip, (0.0, 4.0), (0.0, 4.0), 1.0);
        }
        let union = logical_rects_to_buffer(&[a, b], 1.0, w, h);
        swap_rb_in_rects(slot.data_mut(), w as usize * 4, h as usize, &union);
        swap_rb_in_rects(slot.data_mut(), w as usize * 4, h as usize, &union);
        assert_eq!(
            slot.data(),
            reference.data(),
            "converting the union once must be a pure byte move"
        );

        // NEGATIVE CONTROL: per-move conversion (the shipped behaviour) leaves
        // the overlapping rows swapped.
        let mut per_move = pool_order_pattern(w, h);
        for clip in [a, b] {
            scroll_shift_region_exact(&mut per_move, &clip, (0.0, 4.0), (0.0, 4.0), 1.0);
            let one = logical_rects_to_buffer(&[clip], 1.0, w, h);
            swap_rb_in_rects(per_move.data_mut(), w as usize * 4, h as usize, &one);
        }
        swap_rb_in_rects(per_move.data_mut(), w as usize * 4, h as usize, &union);
        assert_ne!(
            per_move.data(),
            reference.data(),
            "premise: per-move conversion double-converts the overlap"
        );
    }

    #[test]
    fn nc_plain_shift_then_commit_swizzle_recolors_moved_pixels() {
        let (w, h) = (32u32, 32u32);
        let clip = rect(0.0, 0.0, 32.0, 32.0);
        let mk = || {
            let mut p = AzulPixmap::new(w, h).unwrap();
            let d = p.data_mut();
            for y in 0..h as usize {
                for x in 0..w as usize {
                    let o = (y * w as usize + x) * 4;
                    d[o] = (10 + x) as u8;
                    d[o + 1] = (100 + y) as u8;
                    d[o + 2] = (200 - x) as u8;
                    d[o + 3] = 255;
                }
            }
            p
        };
        let swizzle_all = |p: &mut AzulPixmap| {
            let d = p.data_mut();
            for o in (0..d.len()).step_by(4) {
                d.swap(o, o + 2);
            }
        };
        let mut slot = mk();
        swizzle_all(&mut slot);
        let mut reference = mk();
        swizzle_all(&mut reference);
        let strips = scroll_shift_region_exact(&mut reference, &clip, (0.0, 8.0), (0.0, 8.0), 1.0);

        let mut buggy = mk();
        swizzle_all(&mut buggy);
        let _ = scroll_shift_region_exact(&mut buggy, &clip, (0.0, 8.0), (0.0, 8.0), 1.0);
        swizzle_all(&mut buggy); // commit swizzle double-converts the moved block

        let in_strip = |x: usize, y: usize| {
            strips.iter().any(|r| {
                (x as f32) >= r.origin.x
                    && (x as f32) < r.origin.x + r.size.width
                    && (y as f32) >= r.origin.y
                    && (y as f32) < r.origin.y + r.size.height
            })
        };
        let (a, b) = (buggy.data(), reference.data());
        let mut differs = 0usize;
        for y in 0..h as usize {
            for x in 0..w as usize {
                if in_strip(x, y) {
                    continue;
                }
                let o = (y * w as usize + x) * 4;
                if a[o..o + 4] != b[o..o + 4] {
                    differs += 1;
                }
            }
        }
        assert!(
            differs > 0,
            "the buggy combination did not recolor anything — the law above is vacuous"
        );
    }

    #[test]
    fn noop_when_delta_zero() {
        let mut p = xy_pixmap(64, 64);
        let strips = scroll_shift_region(
            &mut p,
            &rect(0.0, 0.0, 64.0, 64.0),
            (0.0, 0.0),
            (0.0, 0.0),
            1.0,
        );
        assert!(
            strips.is_empty(),
            "zero delta must not shift or expose anything"
        );
        // Buffer untouched.
        assert_eq!(at(&p, 10, 20), [10, 20, 0, 255]);
    }

    #[test]
    #[allow(clippy::float_cmp)] // intentional exact compare: change-detection / identity fast-path
                                // / cache-key match
    fn vertical_scroll_one_strip_and_translates() {
        let mut p = xy_pixmap(200, 100);
        // Scroll DOWN by 30 → content moves UP → bottom strip exposed.
        let strips = scroll_shift_region(
            &mut p,
            &rect(0.0, 0.0, 200.0, 100.0),
            (0.0, 30.0),
            (0.0, 30.0),
            1.0,
        );
        assert_eq!(
            strips.len(),
            1,
            "single-axis scroll = one strip, got {strips:?}"
        );
        let s = &strips[0];
        assert!(
            (s.origin.y - (100.0 - s.size.height)).abs() < 0.01 && s.size.width == 200.0,
            "vertical scroll-down must expose a full-width BOTTOM strip, got {s:?}"
        );
        // Kept region (top): (x, y) now holds original (x, y+30).
        assert_eq!(
            at(&p, 50, 10),
            [50, 40, 0, 255],
            "content not translated up by 30"
        );
    }

    #[test]
    #[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
    #[allow(clippy::float_cmp)] // intentional exact compare: change-detection / identity fast-path
                                // / cache-key match
    fn diagonal_pan_two_strips_and_translates() {
        let mut p = xy_pixmap(200, 100);
        // Diagonal scroll down-right by (20, 30): content moves up-left.
        let strips = scroll_shift_region(
            &mut p,
            &rect(0.0, 0.0, 200.0, 100.0),
            (20.0, 30.0),
            (20.0, 30.0),
            1.0,
        );
        assert_eq!(
            strips.len(),
            2,
            "diagonal pan must expose TWO strips (L-shape), got {strips:?}"
        );
        // One full-width strip (the vertical move) + one full-height strip (horizontal).
        let has_h_strip = strips.iter().any(|s| s.size.width == 200.0);
        let has_v_strip = strips.iter().any(|s| s.size.height == 100.0);
        assert!(
            has_h_strip && has_v_strip,
            "expected a full-width AND a full-height strip, got {strips:?}"
        );
        // Kept top-left region: (sx,sy) now holds original (sx+20, sy+30).
        // (50,40) is inside the kept block (bottom strip y>=69, right strip x>=179).
        let got = at(&p, 50, 40);
        assert_eq!(got[0], 70, "x not translated left by 20 (R channel)");
        assert_eq!(got[1], 70, "y not translated up by 30 (G channel)");
    }

    #[test]
    fn shift_only_touches_inside_clip() {
        let mut p = xy_pixmap(200, 100);
        // Clip is a sub-region; everything OUTSIDE must be byte-identical after.
        let clip = rect(8.0, 16.0, 180.0, 60.0); // phys [8,188) x [16,76)
        drop(scroll_shift_region(
            &mut p,
            &clip,
            (0.0, 10.0),
            (0.0, 10.0),
            1.0,
        ));
        for &(x, y) in &[
            (0u32, 0u32),
            (199, 99),
            (100, 5),
            (100, 90),
            (2, 50),
            (190, 50),
        ] {
            assert_eq!(
                at(&p, x, y),
                [(x & 0xFF) as u8, (y & 0xFF) as u8, 0, 255],
                "pixel ({x},{y}) OUTSIDE the clip was modified — scroll leaked past its frame"
            );
        }
        // Inside the kept region it DID move: (50,40) holds original (50,50).
        assert_eq!(
            at(&p, 50, 40),
            [50, 50, 0, 255],
            "inside-clip content not shifted"
        );
    }

    #[test]
    #[allow(clippy::float_cmp)] // test asserts exact float equality on deterministic values
    fn shift_larger_than_region_returns_full_clip() {
        let mut p = xy_pixmap(64, 64);
        let clip = rect(0.0, 0.0, 64.0, 64.0);
        // Shift exceeds the region height → whole clip exposed (no partial strip).
        let strips = scroll_shift_region(&mut p, &clip, (0.0, 100.0), (0.0, 100.0), 1.0);
        assert_eq!(strips.len(), 1);
        assert_eq!(strips[0].size.width, 64.0);
        assert_eq!(strips[0].size.height, 64.0);
    }

    // --- #20 fast-path eligibility ---
    use azul_css::props::basic::color::ColorU;

    use crate::solver3::display_list::{
        BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect,
    };

    fn dl(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList {
            items,
            node_mapping: Vec::new(),
            forced_page_breaks: Vec::new(),
            fixed_position_item_ranges: Vec::new(),
            layout_node_mapping: Vec::new(),
            uniform_text_bgs: Vec::new(),
            text_ink: Vec::new(),
            text_selection_colors: Vec::new(),
            color_bindings: Vec::new(),
            carets: Vec::new(),
            frame_index: crate::solver3::display_list::FrameIndexCell::default(),
            translated_since_painted: std::collections::BTreeSet::new(),
        }
    }
    fn wr(x: f32, y: f32, w: f32, h: f32) -> WindowLogicalRect {
        rect(x, y, w, h).into()
    }
    #[allow(clippy::many_single_char_names)] // domain-standard coordinate/geometry/short-lived
                                             // names
    fn fill(x: f32, y: f32, w: f32, h: f32, a: u8) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: wr(x, y, w, h),
            color: ColorU {
                r: 10,
                g: 20,
                b: 30,
                a,
            },
            border_radius: BorderRadius::default(),
        }
    }
    fn scroll_frame(id: u64) -> DisplayListItem {
        DisplayListItem::PushScrollFrame {
            clip_bounds: wr(0.0, 0.0, 100.0, 100.0),
            content_size: LogicalSize::new(100.0, 1000.0),
            scroll_id: id,
        }
    }

    #[test]
    fn eligible_when_no_backdrop_even_if_transparent() {
        // Transparent content, but nothing painted behind the frame → safe.
        let list = dl(vec![
            scroll_frame(7),
            fill(0.0, 0.0, 100.0, 30.0, 0), // transparent row
            DisplayListItem::PopScrollFrame,
        ]);
        assert!(scroll_fast_path_eligible(
            &list,
            7,
            &rect(0.0, 0.0, 100.0, 100.0),
            (0.0, 0.0),
            (0.0, 0.0)
        ));
    }

    #[test]
    fn eligible_when_backdrop_is_single_uniform_colour() {
        // A SINGLE flat colour covering the whole clip behind transparent content
        // drags invisibly (same colour everywhere) → aggressive policy keeps the
        // fast path. (This is the common body/container background case.)
        let list = dl(vec![
            fill(0.0, 0.0, 100.0, 100.0, 255), // one flat colour covering the clip
            scroll_frame(7),
            fill(0.0, 0.0, 100.0, 30.0, 0), // transparent content
            DisplayListItem::PopScrollFrame,
        ]);
        assert!(scroll_fast_path_eligible(
            &list,
            7,
            &rect(0.0, 0.0, 100.0, 100.0),
            (0.0, 0.0),
            (0.0, 0.0)
        ));
    }

    #[test]
    fn ineligible_when_backdrop_is_non_uniform() {
        // Two DIFFERENT colours behind transparent content → dragging them is
        // visible → must full-repaint.
        let mut left = fill(0.0, 0.0, 50.0, 100.0, 255);
        if let DisplayListItem::Rect { color, .. } = &mut left {
            *color = ColorU {
                r: 200,
                g: 0,
                b: 0,
                a: 255,
            };
        }
        let mut right = fill(50.0, 0.0, 50.0, 100.0, 255);
        if let DisplayListItem::Rect { color, .. } = &mut right {
            *color = ColorU {
                r: 0,
                g: 0,
                b: 200,
                a: 255,
            };
        }
        let list = dl(vec![
            left,
            right,
            scroll_frame(7),
            fill(0.0, 0.0, 100.0, 30.0, 0), // transparent content
            DisplayListItem::PopScrollFrame,
        ]);
        assert!(!scroll_fast_path_eligible(
            &list,
            7,
            &rect(0.0, 0.0, 100.0, 100.0),
            (0.0, 0.0),
            (0.0, 0.0)
        ));
    }

    #[test]
    fn ineligible_when_single_colour_only_partly_covers() {
        // One flat colour that covers only PART of the clip (rest is clear): its
        // edge against the clear would drag visibly → full-repaint.
        let list = dl(vec![
            fill(0.0, 0.0, 100.0, 40.0, 255), // covers only the top 40px
            scroll_frame(7),
            fill(0.0, 0.0, 100.0, 30.0, 0), // transparent content
            DisplayListItem::PopScrollFrame,
        ]);
        assert!(!scroll_fast_path_eligible(
            &list,
            7,
            &rect(0.0, 0.0, 100.0, 100.0),
            (0.0, 0.0),
            (0.0, 0.0)
        ));
    }

    #[test]
    fn eligible_when_backdrop_but_opaque_content_covers() {
        // Backdrop behind, but the scrolling content opaquely covers the clip →
        // nothing behind ever shows through → fast path is safe.
        let list = dl(vec![
            fill(0.0, 0.0, 100.0, 100.0, 255), // backdrop
            scroll_frame(7),
            fill(0.0, 0.0, 100.0, 1000.0, 255), // opaque full-content cover
            DisplayListItem::PopScrollFrame,
        ]);
        assert!(scroll_fast_path_eligible(
            &list,
            7,
            &rect(0.0, 0.0, 100.0, 100.0),
            (0.0, 0.0),
            (0.0, 0.0)
        ));
    }

    #[test]
    fn rect_covered_by_detects_gap() {
        let target = rect(0.0, 0.0, 100.0, 100.0);
        // Single full cover.
        assert!(rect_covered_by(&target, &[rect(0.0, 0.0, 100.0, 100.0)]));
        // Two halves tile it.
        assert!(rect_covered_by(
            &target,
            &[rect(0.0, 0.0, 100.0, 50.0), rect(0.0, 50.0, 100.0, 50.0)]
        ));
        // A gap in the middle is NOT covered.
        assert!(!rect_covered_by(
            &target,
            &[rect(0.0, 0.0, 100.0, 40.0), rect(0.0, 60.0, 100.0, 40.0)]
        ));
        // Empty → not covered.
        assert!(!rect_covered_by(&target, &[]));
    }
}

#[cfg(test)]
mod backdrop_filter_tests {
    use super::*;

    /// The CPU renderer resolves every glyph run through a `FontManager` — there is
    /// no second font table. These display lists carry no text, so an empty manager
    /// is the honest input; a text-bearing test must register its face here.
    fn test_font_manager() -> FontManager<FontRef> {
        FontManager::new(rust_fontconfig::FcFontCache::default()).expect("FontManager::new")
    }

    use azul_core::resources::RendererResources;
    use azul_css::props::{
        basic::{length::PercentageValue, ColorU},
        style::filter::StyleFilter,
    };

    use crate::{
        cpurender::{CpuRenderState, ScrollOffsetMap},
        solver3::display_list::DisplayList,
    };

    fn lrect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition::new(x, y),
            size: LogicalSize::new(w, h),
        }
    }
    // p/x/y/w/d/i are the conventional pixel-access short names
    #[allow(clippy::many_single_char_names)]
    fn px(p: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
        let w = p.width();
        let d = p.data();
        let i = ((y * w + x) * 4) as usize;
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    }

    /// A `backdrop-filter: invert(100%)` must invert the already-composited
    /// backdrop under the element, while leaving pixels outside the element box
    /// untouched.
    #[test]
    fn backdrop_filter_inverts_backdrop_region() {
        let w = 100u32;
        let h = 100u32;

        // Background: a solid blue rect over the whole canvas (root layer).
        // Then a backdrop-filter:invert region over the right half (no own
        // content), so its backdrop (blue) becomes inverted (yellow).
        let blue = ColorU {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        let dl = DisplayList {
            items: vec![
                DisplayListItem::Rect {
                    bounds: lrect(0.0, 0.0, 100.0, 100.0).into(),
                    color: blue,
                    border_radius: BorderRadius::default(),
                },
                DisplayListItem::PushBackdropFilter {
                    bounds: lrect(50.0, 0.0, 50.0, 100.0).into(),
                    filters: vec![StyleFilter::Invert(PercentageValue::new(100.0))],
                },
                DisplayListItem::PopBackdropFilter,
            ],
            ..Default::default()
        };

        let mut comp = CompositorState::new(w, h);
        comp.allocate_layers_from_display_list(&dl, 1.0, &HashMap::new(), &HashMap::new());

        // A backdrop-filter layer must have been allocated.
        assert!(
            comp.layers.values().any(|l| l.is_backdrop_filter),
            "no backdrop-filter layer allocated"
        );

        let rr = RendererResources::default();
        let mut gc = GlyphCache::new();
        let state = CpuRenderState::new(ScrollOffsetMap::new());
        comp.render_layers(&dl, 1.0, &rr, &test_font_manager(), &mut gc, &state)
            .unwrap();

        let mut out = AzulPixmap::new(w, h).unwrap();
        out.fill(0, 0, 0, 255);
        comp.composite_frame(&mut out, 1.0);

        // Left half: untouched blue backdrop.
        let left = px(&out, 10, 50);
        assert_eq!(left, [0, 0, 255, 255], "left half should stay blue");

        // Right half: blue inverted -> (255,255,0).
        let right = px(&out, 75, 50);
        assert!(
            right[0] > 200 && right[1] > 200 && right[2] < 60,
            "right half backdrop should be inverted to yellow, got {right:?}"
        );
    }
}

// ============================================================================
// Adversarial unit tests (autotest fleet)
//
// Focus: the compositor's numeric edges — NaN/inf/negative/zero `dpi_factor`,
// saturating float→int casts, clip/region clamping, damage-rect arithmetic and
// the malformed-display-list paths that the doc comments claim panic.
// ============================================================================
#[cfg(test)]
#[allow(clippy::float_cmp)] // deterministic float values: exact compare is the assertion
#[allow(clippy::many_single_char_names)] // domain-standard coordinate/pixel short names
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry short names
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
mod autotest_generated {

    /// The CPU renderer resolves every glyph run through a `FontManager` — there is
    /// no second font table. These display lists carry no text, so an empty manager
    /// is the honest input; a text-bearing test must register its face here.
    fn test_font_manager() -> FontManager<FontRef> {
        FontManager::new(rust_fontconfig::FcFontCache::default()).expect("FontManager::new")
    }
    use std::{
        collections::{BTreeMap, BTreeSet, HashMap},
        sync::Arc,
    };

    use azul_core::{
        dom::DomId,
        resources::{RendererResources, TransformKey},
        transform::ComputedTransform3D,
    };
    use azul_css::props::{
        basic::{angle::AngleValue, color::ColorU, length::PercentageValue, pixel::PixelValue},
        style::filter::{StyleBlur, StyleFilter},
    };

    use super::*;
    use crate::{
        cpurender::{CpuRenderState, ScrollOffsetMap},
        solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect},
    };

    // ---------------------------------------------------------------- helpers

    fn lr(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition::new(x, y),
            size: LogicalSize::new(w, h),
        }
    }
    fn wlr(x: f32, y: f32, w: f32, h: f32) -> WindowLogicalRect {
        lr(x, y, w, h).into()
    }
    fn dlist(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList {
            items,
            ..Default::default()
        }
    }
    fn rect_item(x: f32, y: f32, w: f32, h: f32, color: ColorU) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: wlr(x, y, w, h),
            color,
            border_radius: BorderRadius::default(),
        }
    }
    fn opaque_rect(x: f32, y: f32, w: f32, h: f32) -> DisplayListItem {
        rect_item(
            x,
            y,
            w,
            h,
            ColorU {
                r: 10,
                g: 20,
                b: 30,
                a: 255,
            },
        )
    }
    fn push_scroll(id: u64, x: f32, y: f32, w: f32, h: f32) -> DisplayListItem {
        DisplayListItem::PushScrollFrame {
            clip_bounds: wlr(x, y, w, h),
            content_size: LogicalSize::new(w, h * 10.0),
            scroll_id: id,
        }
    }
    /// Pixmap where each pixel encodes its own coordinates (R = x, G = y), so a
    /// shift can be checked as an exact translation.
    fn xy_map(w: u32, h: u32) -> AzulPixmap {
        let mut p = AzulPixmap::new(w, h).unwrap();
        let d = p.data_mut();
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                d[i] = (x & 0xFF) as u8;
                d[i + 1] = (y & 0xFF) as u8;
                d[i + 2] = 0;
                d[i + 3] = 255;
            }
        }
        p
    }
    fn solid(w: u32, h: u32, c: [u8; 4]) -> AzulPixmap {
        let mut p = AzulPixmap::new(w, h).unwrap();
        p.fill(c[0], c[1], c[2], c[3]);
        p
    }
    fn at(p: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
        let w = p.width();
        let d = p.data();
        let i = ((y * w + x) * 4) as usize;
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    }
    fn render_deps() -> (RendererResources, GlyphCache, CpuRenderState) {
        (
            RendererResources::default(),
            GlyphCache::new(),
            CpuRenderState::new(ScrollOffsetMap::new()),
        )
    }

    // ============================== CompositorState::new (constructor) =======

    #[test]
    fn compositor_new_zero_viewport_does_not_panic() {
        // AzulPixmap::new(0, 0) returns None — Layer::new must clamp to 1×1
        // instead of unwrapping a None.
        let c = CompositorState::new(0, 0);
        assert_eq!(c.layers.len(), 1, "only the root layer exists after new()");
        assert_eq!(c.root_layer, LayerId(0));
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(
            (root.pixbuf.width(), root.pixbuf.height()),
            (1, 1),
            "a 0×0 viewport must degrade to a 1×1 pixbuf, not an empty/absent one"
        );
        assert_eq!(root.bounds.size.width, 0.0);
        assert_eq!(root.bounds.size.height, 0.0);
    }

    #[test]
    fn compositor_new_invariants_hold() {
        let c = CompositorState::new(800, 600);
        assert_eq!(c.layers.len(), 1);
        assert_eq!(c.next_layer_id_peek(), 1, "root consumes id 0");
        assert!(c.previous_positions.is_empty());
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(root.id, LayerId(0));
        assert_eq!(root.bounds.size.width, 800.0);
        assert_eq!(root.bounds.size.height, 600.0);
        assert_eq!((root.pixbuf.width(), root.pixbuf.height()), (800, 600));
        assert_eq!(root.pixbuf.data().len(), 800 * 600 * 4);
        assert_eq!(
            at(&root.pixbuf, 0, 0),
            [255, 255, 255, 255],
            "root starts opaque white"
        );
        assert_eq!(root.opacity, 1.0);
        assert!(root.children.is_empty());
        assert!(root.damage.is_empty());
    }

    // ============================== alloc_layer_id / next_layer_id_peek ======

    #[test]
    fn alloc_layer_id_is_unique_and_monotonic() {
        let mut c = CompositorState::new(4, 4);
        let ids: Vec<LayerId> = (0..1000).map(|_| c.alloc_layer_id()).collect();
        for (i, id) in ids.iter().enumerate() {
            assert_eq!(*id, LayerId(i as u64 + 1), "ids must be dense + monotonic");
        }
        assert_eq!(c.next_layer_id_peek(), 1001);
    }

    #[test]
    fn next_layer_id_peek_is_side_effect_free() {
        let mut c = CompositorState::new(4, 4);
        let before = c.next_layer_id_peek();
        assert_eq!(
            before,
            c.next_layer_id_peek(),
            "peek must not mutate the counter"
        );
        let _ = c.alloc_layer_id();
        assert_eq!(c.next_layer_id_peek(), before + 1);
    }

    #[test]
    fn alloc_layer_id_at_u64_max_boundary() {
        // The last id that can be handed out without overflowing the counter.
        let mut c = CompositorState::new(4, 4);
        c.next_layer_id = u64::MAX - 1;
        assert_eq!(c.alloc_layer_id(), LayerId(u64::MAX - 1));
        assert_eq!(c.next_layer_id_peek(), u64::MAX);
    }

    // ============================== Layer::new (constructor) =================

    #[test]
    fn layer_new_zero_pixels_clamps_to_1x1_and_sets_defaults() {
        let l = Layer::new(LayerId(9), lr(1.0, 2.0, 3.0, 4.0), 0, 0);
        assert_eq!(l.id, LayerId(9));
        assert_eq!((l.pixbuf.width(), l.pixbuf.height()), (1, 1));
        assert_eq!(l.bounds.origin.x, 1.0);
        assert_eq!(l.bounds.size.height, 4.0);
        assert_eq!(l.opacity, 1.0);
        assert_eq!(l.scroll_offset, (0.0, 0.0));
        assert_eq!(l.display_list_range, (0, 0));
        assert!(l.damage.is_empty());
        assert!(l.children.is_empty());
        assert!(l.filters.is_empty());
        assert!(!l.is_backdrop_filter);
        assert!(l.scroll_id.is_none());
        assert!(l.composite_dirty);
        assert!(l.transform.is_identity(IDENTITY_EPSILON_F64));
    }

    #[test]
    fn layer_new_with_nan_bounds_does_not_panic() {
        let nan_bounds = lr(f32::NAN, f32::NAN, f32::NAN, f32::NAN);
        let l = Layer::new(LayerId(1), nan_bounds, 2, 3);
        assert_eq!((l.pixbuf.width(), l.pixbuf.height()), (2, 3));
        assert!(l.bounds.size.width.is_nan(), "bounds are stored verbatim");
    }

    // ============================== find_matching_pop =======================

    #[test]
    fn find_matching_pop_on_empty_items_returns_len() {
        let items: Vec<DisplayListItem> = Vec::new();
        assert_eq!(find_matching_pop(&items, 0, MatchKind::ScrollFrame), 0);
    }

    #[test]
    fn find_matching_pop_start_past_end_returns_len() {
        // `skip(start + 1)` past the end must yield an empty iterator, not panic.
        let items = vec![
            push_scroll(1, 0.0, 0.0, 10.0, 10.0),
            DisplayListItem::PopScrollFrame,
        ];
        assert_eq!(find_matching_pop(&items, 10, MatchKind::ScrollFrame), 2);
        assert_eq!(find_matching_pop(&items, 1_000_000, MatchKind::Opacity), 2);
    }

    #[test]
    fn find_matching_pop_unmatched_push_returns_len() {
        let items = vec![
            push_scroll(1, 0.0, 0.0, 10.0, 10.0),
            opaque_rect(0.0, 0.0, 5.0, 5.0),
        ];
        assert_eq!(
            find_matching_pop(&items, 0, MatchKind::ScrollFrame),
            2,
            "a Push with no Pop must clamp to items.len()"
        );
    }

    #[test]
    fn find_matching_pop_respects_nesting() {
        let items = vec![
            push_scroll(1, 0.0, 0.0, 10.0, 10.0),
            push_scroll(2, 0.0, 0.0, 5.0, 5.0),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
        ];
        assert_eq!(
            find_matching_pop(&items, 0, MatchKind::ScrollFrame),
            3,
            "outer pop"
        );
        assert_eq!(
            find_matching_pop(&items, 1, MatchKind::ScrollFrame),
            2,
            "inner pop"
        );
    }

    #[test]
    fn find_matching_pop_ignores_other_kinds() {
        let items = vec![
            push_scroll(1, 0.0, 0.0, 10.0, 10.0),
            DisplayListItem::PopOpacity,
            DisplayListItem::PopFilter,
            DisplayListItem::PopScrollFrame,
        ];
        assert_eq!(find_matching_pop(&items, 0, MatchKind::ScrollFrame), 3);
    }

    #[test]
    fn find_matching_pop_extra_pops_do_not_underflow_depth() {
        // depth is a u32: a stream of stray Pops must not wrap it below zero.
        let items = vec![
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
        ];
        assert_eq!(find_matching_pop(&items, 0, MatchKind::ScrollFrame), 1);
    }

    // ============================== scroll_shift_region =====================

    #[test]
    fn scroll_shift_zero_dpi_is_a_noop() {
        let mut p = xy_map(64, 64);
        let strips = scroll_shift_region(
            &mut p,
            &lr(0.0, 0.0, 64.0, 64.0),
            (0.0, 30.0),
            (0.0, 30.0),
            0.0,
        );
        assert!(
            strips.is_empty(),
            "dpi 0 → 0 physical px moved → nothing exposed"
        );
        assert_eq!(at(&p, 10, 20), [10, 20, 0, 255], "buffer must be untouched");
    }

    #[test]
    fn scroll_shift_nan_dpi_is_a_noop() {
        let mut p = xy_map(64, 64);
        let strips = scroll_shift_region(
            &mut p,
            &lr(0.0, 0.0, 64.0, 64.0),
            (0.0, 30.0),
            (0.0, 30.0),
            f32::NAN,
        );
        assert!(
            strips.is_empty(),
            "NaN casts to 0 px — no move, no exposure"
        );
        assert_eq!(at(&p, 10, 20), [10, 20, 0, 255]);
    }

    #[test]
    fn scroll_shift_nan_offsets_are_a_noop() {
        let mut p = xy_map(64, 64);
        let strips = scroll_shift_region(
            &mut p,
            &lr(0.0, 0.0, 64.0, 64.0),
            (f32::NAN, f32::NAN),
            (f32::NAN, f32::NAN),
            1.0,
        );
        assert!(strips.is_empty());
        assert_eq!(at(&p, 10, 20), [10, 20, 0, 255]);
    }

    #[test]
    fn scroll_shift_negative_dpi_is_a_noop() {
        // A negative scale collapses the clamped clip region to zero width.
        let mut p = xy_map(64, 64);
        let strips = scroll_shift_region(
            &mut p,
            &lr(0.0, 0.0, 64.0, 64.0),
            (0.0, 10.0),
            (0.0, 10.0),
            -1.0,
        );
        assert!(strips.is_empty(), "negative dpi → empty region → no move");
        assert_eq!(at(&p, 10, 20), [10, 20, 0, 255]);
    }

    #[test]
    fn scroll_shift_clip_entirely_outside_pixmap_is_a_noop() {
        let mut p = xy_map(64, 64);
        let strips = scroll_shift_region(
            &mut p,
            &lr(500.0, 500.0, 10.0, 10.0),
            (0.0, 10.0),
            (0.0, 10.0),
            1.0,
        );
        assert!(
            strips.is_empty(),
            "off-screen clip clamps to an empty region"
        );
        assert_eq!(at(&p, 63, 63), [63, 63, 0, 255]);
    }

    #[test]
    fn scroll_shift_huge_offset_returns_whole_clip() {
        let mut p = xy_map(64, 64);
        let clip = lr(0.0, 0.0, 64.0, 64.0);
        let strips = scroll_shift_region(&mut p, &clip, (0.0, 1.0e9), (0.0, 1.0e9), 1.0);
        assert_eq!(
            strips.len(),
            1,
            "shift ≥ region → caller repaints the whole clip"
        );
        assert_eq!(strips[0].size.width, 64.0);
        assert_eq!(strips[0].size.height, 64.0);
        assert_eq!(
            at(&p, 10, 20),
            [10, 20, 0, 255],
            "memmove is skipped entirely"
        );
    }

    #[test]
    fn scroll_shift_infinite_dpi_returns_whole_clip() {
        let mut p = xy_map(64, 64);
        let clip = lr(0.0, 0.0, 64.0, 64.0);
        // inf saturates the px delta to i32::MAX → "exceeds region" branch.
        let strips = scroll_shift_region(&mut p, &clip, (0.0, 10.0), (0.0, 10.0), f32::INFINITY);
        assert_eq!(strips.len(), 1);
        assert_eq!(strips[0].size.height, 64.0);
    }

    #[test]
    fn scroll_shift_clip_larger_than_pixmap_keeps_strip_on_screen() {
        // Regression guard for the documented "stale duplicated band": the strip
        // must come from the CLAMPED region, so it always lands inside the pixmap.
        let mut p = xy_map(64, 64);
        let clip = lr(-100.0, -100.0, 400.0, 400.0);
        let strips = scroll_shift_region(&mut p, &clip, (0.0, 10.0), (0.0, 10.0), 1.0);
        assert_eq!(strips.len(), 1);
        let s = &strips[0];
        assert_eq!(s.origin.x, 0.0);
        assert_eq!(s.size.width, 64.0);
        assert!(
            s.origin.y >= 0.0 && s.origin.y + s.size.height <= 64.0,
            "exposed strip must stay inside the pixmap, got {s:?}"
        );
        assert_eq!(
            at(&p, 50, 10),
            [50, 20, 0, 255],
            "content translated up by 10"
        );
    }

    #[test]
    fn scroll_shift_rounds_absolute_offsets_not_the_delta() {
        // The doc promises round(new·dpi) − round(prev·dpi): at dpi 2 a +0.25
        // logical step is 0.5 physical px, which must NOT round to 1 px each frame.
        let mut p = xy_map(64, 64);
        let clip = lr(0.0, 0.0, 32.0, 32.0);
        let strips = scroll_shift_region(&mut p, &clip, (0.0, 0.25), (0.0, 10.25), 2.0);
        // round(10.25*2)=21 (round-half-away-from-zero on .5), round(10.0*2)=20 → 1px.
        assert_eq!(strips.len(), 1, "a 1px move exposes exactly one strip");
        assert_eq!(
            at(&p, 5, 0),
            [5, 1, 0, 255],
            "moved up by exactly 1 physical px"
        );
    }

    // ============================== shift_*_1d / shift_diagonal_2d ==========

    #[test]
    fn shift_vertical_1d_zero_delta_is_a_noop() {
        let mut p = xy_map(8, 8);
        let before = p.data().to_vec();
        shift_vertical_1d(p.data_mut(), 8, 0, 0, 8, 8, 0);
        assert_eq!(
            p.data(),
            &before[..],
            "px_dy = 0 must not touch a single byte"
        );
    }

    #[test]
    fn shift_vertical_1d_delta_larger_than_region_is_a_noop() {
        let mut p = xy_map(8, 8);
        let before = p.data().to_vec();
        shift_vertical_1d(p.data_mut(), 8, 0, 0, 8, 8, 100);
        assert_eq!(
            p.data(),
            &before[..],
            "|px_dy| ≥ height → empty row range, no panic"
        );
        shift_vertical_1d(p.data_mut(), 8, 0, 0, 8, 8, -100);
        assert_eq!(p.data(), &before[..]);
    }

    #[test]
    fn shift_vertical_1d_moves_content_up_and_down() {
        let mut p = xy_map(8, 8);
        shift_vertical_1d(p.data_mut(), 8, 0, 0, 8, 8, 2); // content up by 2
        assert_eq!(
            at(&p, 3, 0),
            [3, 2, 0, 255],
            "row 0 now holds original row 2"
        );
        assert_eq!(
            at(&p, 3, 5),
            [3, 7, 0, 255],
            "row 5 now holds original row 7"
        );

        let mut q = xy_map(8, 8);
        shift_vertical_1d(q.data_mut(), 8, 0, 0, 8, 8, -3); // content down by 3
        assert_eq!(
            at(&q, 3, 7),
            [3, 4, 0, 255],
            "row 7 now holds original row 4"
        );
        assert_eq!(
            at(&q, 3, 3),
            [3, 0, 0, 255],
            "row 3 now holds original row 0"
        );
    }

    #[test]
    fn shift_horizontal_1d_zero_delta_is_a_noop() {
        let mut p = xy_map(8, 8);
        let before = p.data().to_vec();
        shift_horizontal_1d(p.data_mut(), 8, 0, 0, 8, 8, 0);
        assert_eq!(p.data(), &before[..]);
    }

    #[test]
    fn shift_horizontal_1d_max_valid_shift_keeps_one_column() {
        // px_dx = region_w - 1 is the largest shift scroll_shift_region can pass
        // through (it early-returns at >= region_w): the copy must not underflow.
        let mut p = xy_map(8, 8);
        shift_horizontal_1d(p.data_mut(), 8, 0, 0, 8, 8, 7);
        assert_eq!(
            at(&p, 0, 4),
            [7, 4, 0, 255],
            "col 0 now holds original col 7"
        );

        let mut q = xy_map(8, 8);
        shift_horizontal_1d(q.data_mut(), 8, 0, 0, 8, 8, -7);
        assert_eq!(
            at(&q, 7, 4),
            [0, 4, 0, 255],
            "col 7 now holds original col 0"
        );
    }

    #[test]
    fn shift_horizontal_1d_only_touches_the_clip_columns() {
        let mut p = xy_map(8, 8);
        shift_horizontal_1d(p.data_mut(), 8, 2, 1, 6, 3, 1);
        // Outside the clip rows/cols: untouched.
        assert_eq!(at(&p, 0, 0), [0, 0, 0, 255]);
        assert_eq!(at(&p, 7, 2), [7, 2, 0, 255], "col 7 is outside cx0..cx1");
        assert_eq!(at(&p, 3, 7), [3, 7, 0, 255], "row 7 is outside cy0..cy1");
        // Inside: shifted left by 1.
        assert_eq!(at(&p, 2, 1), [3, 1, 0, 255]);
    }

    #[test]
    fn shift_diagonal_2d_full_width_shift_is_a_noop() {
        let mut p = xy_map(8, 8);
        let before = p.data().to_vec();
        shift_diagonal_2d(p.data_mut(), 8, 0, 0, 8, 8, 8, 1); // span_cols == 0
        assert_eq!(p.data(), &before[..], "nothing left to keep → early return");
    }

    #[test]
    fn shift_diagonal_2d_translates_both_axes_in_one_pass() {
        let mut p = xy_map(8, 8);
        shift_diagonal_2d(p.data_mut(), 8, 0, 0, 8, 8, 2, 3); // content up-left
        assert_eq!(at(&p, 0, 0), [2, 3, 0, 255], "(0,0) holds original (2,3)");
        assert_eq!(at(&p, 5, 4), [7, 7, 0, 255], "(5,4) holds original (7,7)");

        let mut q = xy_map(8, 8);
        shift_diagonal_2d(q.data_mut(), 8, 0, 0, 8, 8, -2, -3); // content down-right
        assert_eq!(at(&q, 7, 7), [5, 4, 0, 255], "(7,7) holds original (5,4)");
    }

    // ============================== rect_covered_by =========================

    #[test]
    fn rect_covered_by_empty_covers_is_false() {
        assert!(!rect_covered_by(&lr(0.0, 0.0, 10.0, 10.0), &[]));
    }

    #[test]
    fn rect_covered_by_degenerate_target_is_vacuously_covered() {
        let cover = [lr(0.0, 0.0, 10.0, 10.0)];
        // No sample points → the "every sample is inside" predicate holds.
        assert!(
            rect_covered_by(&lr(0.0, 0.0, 0.0, 0.0), &cover),
            "zero-size target"
        );
        assert!(
            rect_covered_by(&lr(0.0, 0.0, -50.0, -50.0), &cover),
            "negative-size target"
        );
        assert!(
            rect_covered_by(&lr(0.0, 0.0, f32::NAN, f32::NAN), &cover),
            "NaN target must terminate (no infinite while-float loop) and be defined"
        );
    }

    #[test]
    fn rect_covered_by_tolerates_sub_4px_gaps_but_not_wide_ones() {
        let target = lr(0.0, 0.0, 100.0, 100.0);
        // 1px gap at y ∈ [49, 50) — no 4px sample lands in it → still "covered".
        assert!(rect_covered_by(
            &target,
            &[lr(0.0, 0.0, 100.0, 49.0), lr(0.0, 50.0, 100.0, 50.0)]
        ));
        // 20px gap → sampled → not covered.
        assert!(!rect_covered_by(
            &target,
            &[lr(0.0, 0.0, 100.0, 40.0), lr(0.0, 60.0, 100.0, 40.0)]
        ));
    }

    // ============================== rects_overlap_or_adjacent ===============

    #[test]
    fn rects_touching_with_zero_gap_are_adjacent() {
        let a = lr(0.0, 0.0, 10.0, 10.0);
        let b = lr(10.0, 0.0, 10.0, 10.0);
        assert!(
            rects_overlap_or_adjacent(&a, &b, 0.0),
            "shared edge counts as adjacent"
        );
        assert!(!rects_overlap_or_adjacent(
            &a,
            &lr(11.0, 0.0, 10.0, 10.0),
            0.0
        ));
    }

    #[test]
    fn rects_overlap_negative_gap_requires_real_overlap() {
        let a = lr(0.0, 0.0, 10.0, 10.0);
        let b = lr(10.0, 0.0, 10.0, 10.0);
        assert!(
            !rects_overlap_or_adjacent(&a, &b, -1.0),
            "a negative gap must SHRINK the test, not widen it"
        );
        assert!(rects_overlap_or_adjacent(
            &a,
            &lr(5.0, 0.0, 10.0, 10.0),
            -1.0
        ));
    }

    #[test]
    fn rects_overlap_nan_inputs_are_false_not_panics() {
        let a = lr(0.0, 0.0, 10.0, 10.0);
        let nan = lr(f32::NAN, f32::NAN, f32::NAN, f32::NAN);
        assert!(
            !rects_overlap_or_adjacent(&a, &nan, 0.0),
            "NaN compares false everywhere"
        );
        assert!(
            !rects_overlap_or_adjacent(&a, &a, f32::NAN),
            "NaN gap → false"
        );
    }

    #[test]
    fn rects_overlap_infinite_gap_swallows_everything() {
        let a = lr(0.0, 0.0, 1.0, 1.0);
        let b = lr(1.0e9, 1.0e9, 1.0, 1.0);
        assert!(rects_overlap_or_adjacent(&a, &b, f32::INFINITY));
    }

    // ============================== coalesce_damage_rects ===================

    #[test]
    fn coalesce_empty_and_single_are_untouched() {
        let mut v: Vec<LogicalRect> = Vec::new();
        coalesce_damage_rects(&mut v);
        assert!(v.is_empty());
        let mut one = vec![lr(1.0, 2.0, 3.0, 4.0)];
        coalesce_damage_rects(&mut one);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].origin.x, 1.0);
    }

    #[test]
    fn coalesce_merges_identical_and_chained_rects() {
        let mut v = vec![lr(0.0, 0.0, 10.0, 10.0), lr(0.0, 0.0, 10.0, 10.0)];
        coalesce_damage_rects(&mut v);
        assert_eq!(v.len(), 1, "duplicates must collapse");

        let mut chain = vec![
            lr(0.0, 0.0, 10.0, 10.0),
            lr(5.0, 0.0, 10.0, 10.0),
            lr(10.0, 0.0, 10.0, 10.0),
        ];
        coalesce_damage_rects(&mut chain);
        assert_eq!(
            chain.len(),
            1,
            "an overlapping chain collapses transitively"
        );
        assert_eq!(chain[0].size.width, 20.0);
    }

    #[test]
    fn coalesce_keeps_distant_rects_separate() {
        let mut v = vec![lr(0.0, 0.0, 10.0, 10.0), lr(500.0, 500.0, 10.0, 10.0)];
        coalesce_damage_rects(&mut v);
        assert_eq!(v.len(), 2);
    }

    #[test]
    fn coalesce_rejects_perpendicular_strip_union() {
        // The documented anti-ballooning guard: a vertical + a horizontal
        // scrollbar strip touch at a corner but their union is the viewport.
        let mut v = vec![lr(990.0, 0.0, 10.0, 1000.0), lr(0.0, 990.0, 1000.0, 10.0)];
        coalesce_damage_rects(&mut v);
        assert_eq!(
            v.len(),
            2,
            "union would be 100× the painted area — must stay split"
        );
    }

    #[test]
    fn coalesce_does_not_let_a_big_rect_swallow_its_neighbours() {
        // A side pane's repaint next to a thin strip of the bar above: the
        // union is half again the pane, yet nearly all of the added area was
        // never damaged. Merge after merge such unions grew into the window.
        let pane = lr(0.0, 0.0, 500.0, 800.0);
        let strip = lr(505.0, 30.0, 160.0, 7.0);
        let mut v = vec![pane, strip];
        coalesce_damage_rects(&mut v);
        assert_eq!(v.len(), 2, "the strip stays its own rect: {v:?}");
    }

    #[test]
    fn coalesce_with_nan_rects_terminates() {
        // NaN comparisons are always false → no merge, and the fixpoint loop
        // must still terminate rather than spin.
        let mut v = vec![
            lr(f32::NAN, f32::NAN, f32::NAN, f32::NAN),
            lr(0.0, 0.0, 10.0, 10.0),
            lr(f32::NAN, 0.0, 10.0, 10.0),
        ];
        coalesce_damage_rects(&mut v);
        assert_eq!(v.len(), 3);
    }

    // ============================== compute_resize_damage ===================

    #[test]
    fn resize_damage_shrink_or_equal_is_empty() {
        assert!(compute_resize_damage(100.0, 100.0, 100.0, 100.0).is_empty());
        assert!(
            compute_resize_damage(100.0, 100.0, 50.0, 50.0).is_empty(),
            "grow-only"
        );
    }

    #[test]
    fn resize_damage_grow_both_axes_gives_right_and_bottom_strips() {
        let r = compute_resize_damage(100.0, 100.0, 200.0, 150.0);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].origin.x, 100.0, "right strip starts at the old width");
        assert_eq!(r[0].size.width, 100.0);
        assert_eq!(r[0].size.height, 150.0, "right strip spans the NEW height");
        assert_eq!(
            r[1].origin.y, 100.0,
            "bottom strip starts at the old height"
        );
        assert_eq!(
            r[1].size.width, 100.0,
            "bottom strip is min(old, new) wide — no overdraw"
        );
        assert_eq!(r[1].size.height, 50.0);
    }

    #[test]
    fn resize_damage_zero_and_nan_are_defined() {
        assert!(compute_resize_damage(0.0, 0.0, 0.0, 0.0).is_empty());
        assert_eq!(compute_resize_damage(0.0, 0.0, 10.0, 10.0).len(), 2);
        assert!(
            compute_resize_damage(f32::NAN, f32::NAN, f32::NAN, f32::NAN).is_empty(),
            "NaN > NaN is false → no damage, no panic"
        );
        assert!(compute_resize_damage(f32::NAN, f32::NAN, 10.0, 10.0).is_empty());
    }

    #[test]
    fn resize_damage_infinite_new_size_does_not_panic() {
        let r = compute_resize_damage(0.0, 0.0, f32::INFINITY, f32::INFINITY);
        assert_eq!(r.len(), 2);
        assert!(
            r[0].size.width.is_infinite(),
            "inf propagates, but nothing panics"
        );
    }

    // ============================== compare_region ==========================

    #[test]
    fn compare_region_identical_pixmaps_report_zero() {
        let a = solid(4, 4, [1, 2, 3, 255]);
        let b = solid(4, 4, [1, 2, 3, 255]);
        assert_eq!(compare_region(&a, &b, 0, 0, 4, 4, 0), 0);
    }

    #[test]
    fn compare_region_threshold_255_never_counts_a_pixel() {
        // Max per-channel distance is 255, and the test is strictly `>`.
        let a = solid(4, 4, [0, 0, 0, 255]);
        let b = solid(4, 4, [255, 255, 255, 255]);
        assert_eq!(
            compare_region(&a, &b, 0, 0, 4, 4, 255),
            0,
            "saturated threshold = blind"
        );
        assert_eq!(
            compare_region(&a, &b, 0, 0, 4, 4, 254),
            16,
            "one below → every pixel"
        );
        assert_eq!(compare_region(&a, &b, 0, 0, 4, 4, 0), 16);
    }

    #[test]
    fn compare_region_ignores_the_alpha_channel() {
        let a = solid(4, 4, [9, 9, 9, 255]);
        let b = solid(4, 4, [9, 9, 9, 0]);
        assert_eq!(
            compare_region(&a, &b, 0, 0, 4, 4, 0),
            0,
            "only RGB is compared"
        );
    }

    #[test]
    fn compare_region_clamps_oversized_and_empty_regions() {
        let a = solid(4, 4, [0, 0, 0, 255]);
        let b = solid(4, 4, [255, 255, 255, 255]);
        assert_eq!(
            compare_region(&a, &b, 0, 0, u32::MAX, u32::MAX, 0),
            16,
            "w/h are clamped to the pixmaps — no OOB, no overflow"
        );
        assert_eq!(compare_region(&a, &b, 0, 0, 0, 0, 0), 0, "empty region");
        assert_eq!(
            compare_region(&a, &b, u32::MAX, u32::MAX, 0, 0, 0),
            0,
            "origin at u32::MAX with a zero extent must not overflow x + w"
        );
    }

    #[test]
    fn compare_region_with_mismatched_pixmap_sizes_uses_the_overlap() {
        let a = solid(4, 4, [0, 0, 0, 255]);
        let b = solid(2, 2, [255, 255, 255, 255]);
        assert_eq!(
            compare_region(&a, &b, 0, 0, 4, 4, 0),
            4,
            "iteration clamps to min(a, b) — the 2×2 overlap"
        );
    }

    // ============================== opaque_fill_rect ========================

    #[test]
    fn opaque_fill_rect_accepts_only_opaque_square_rects() {
        assert!(opaque_fill_rect(&opaque_rect(1.0, 2.0, 3.0, 4.0)).is_some());
        assert!(
            opaque_fill_rect(&rect_item(
                0.0,
                0.0,
                1.0,
                1.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 254
                }
            ))
            .is_none(),
            "a = 254 is not fully opaque"
        );
        let rounded = DisplayListItem::Rect {
            bounds: wlr(0.0, 0.0, 10.0, 10.0),
            color: ColorU {
                r: 0,
                g: 0,
                b: 0,
                a: 255,
            },
            border_radius: BorderRadius {
                top_left: 0.1,
                top_right: 0.0,
                bottom_left: 0.0,
                bottom_right: 0.0,
            },
        };
        assert!(
            opaque_fill_rect(&rounded).is_none(),
            "any corner radius disqualifies"
        );
        assert!(opaque_fill_rect(&DisplayListItem::PopScrollFrame).is_none());
        let b = opaque_fill_rect(&opaque_rect(1.0, 2.0, 3.0, 4.0)).unwrap();
        assert_eq!((b.origin.x, b.size.height), (1.0, 4.0));
    }

    // ============================== scroll_fast_path_eligible ===============

    #[test]
    fn fast_path_eligible_when_no_such_frame() {
        assert!(scroll_fast_path_eligible(
            &dlist(vec![]),
            3,
            &lr(0.0, 0.0, 10.0, 10.0),
            (0.0, 0.0),
            (0.0, 0.0)
        ));
    }

    #[test]
    fn fast_path_for_a_nested_frame_holds_while_nothing_around_it_is_scrolled() {
        // A scroll box inside another scroll frame - on a page taller than
        // its window, every scroll box sits inside the PAGE's frame. Inner
        // clip_bounds are in the OUTER frame's content space; the caller
        // hands the clip over where it is ON SCREEN (`collect_scroll_shifts`).
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 100.0, 100.0),
            push_scroll(2, 0.0, 0.0, 50.0, 50.0),
            opaque_rect(0.0, 0.0, 50.0, 500.0),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
        ]);
        // Nothing around it scrolled: the clip on screen IS the display-list
        // clip, every coordinate the check reads is on screen, and the
        // memmove moves the right region.
        assert!(
            scroll_fast_path_eligible(&list, 2, &lr(0.0, 0.0, 50.0, 50.0), (0.0, 0.0), (0.0, 0.0)),
            "a frame nested in an unscrolled one keeps the fast path"
        );
        // The outer frame scrolled by 20: the content around the inner frame
        // is placed by an offset this check does not know - full repaint.
        assert!(
            !scroll_fast_path_eligible(&list, 2, &lr(0.0, -20.0, 50.0, 50.0), (0.0, 0.0), (0.0, 0.0)),
            "a frame nested in a scrolled one must fall back to a full repaint"
        );
        assert!(
            scroll_fast_path_eligible(
                &list,
                1,
                &lr(0.0, 0.0, 100.0, 100.0),
                (0.0, 0.0),
                (0.0, 0.0)
            ),
            "the outer frame is still eligible (nothing painted behind it)"
        );
    }

    #[test]
    fn fast_path_zero_area_clip_does_not_divide_by_zero() {
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 0.0, 0.0),
            opaque_rect(0.0, 0.0, 10.0, 10.0),
            DisplayListItem::PopScrollFrame,
        ]);
        // clip_area is max(1.0)-guarded; must return a bool, not panic.
        assert!(scroll_fast_path_eligible(
            &list,
            1,
            &lr(0.0, 0.0, 0.0, 0.0),
            (0.0, 0.0),
            (0.0, 0.0)
        ));
    }

    #[test]
    fn fast_path_checks_coverage_at_both_offsets() {
        // Content covers the clip only while the frame is at offset 0; scrolled
        // by 60 it uncovers the bottom half, exposing a partial backdrop.
        let list = dlist(vec![
            opaque_rect(0.0, 0.0, 100.0, 40.0), // partial backdrop (≥10% of clip)
            push_scroll(7, 0.0, 0.0, 100.0, 100.0),
            opaque_rect(0.0, 0.0, 100.0, 100.0), // covers the clip at offset 0 only
            DisplayListItem::PopScrollFrame,
        ]);
        let clip = lr(0.0, 0.0, 100.0, 100.0);
        assert!(scroll_fast_path_eligible(
            &list,
            7,
            &clip,
            (0.0, 0.0),
            (0.0, 0.0)
        ));
        assert!(
            !scroll_fast_path_eligible(&list, 7, &clip, (0.0, 60.0), (0.0, 0.0)),
            "coverage must hold at the NEW offset too, not just the old one"
        );
        assert!(
            !scroll_fast_path_eligible(&list, 7, &clip, (0.0, 0.0), (0.0, 60.0)),
            "…and at the OLD offset, where the dragged pixels were rendered"
        );
    }

    // ============================== overlay_rects_after_frame ================

    #[test]
    fn overlay_rects_empty_without_a_matching_frame() {
        let list = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        assert!(overlay_rects_after_frame(&list, 99, &lr(0.0, 0.0, 10.0, 10.0)).is_empty());
    }

    #[test]
    fn overlay_rects_require_strict_overlap_and_are_clipped() {
        let clip = lr(0.0, 0.0, 100.0, 100.0);
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 100.0, 100.0),
            opaque_rect(0.0, 0.0, 100.0, 500.0), // inside the frame — not an overlay
            DisplayListItem::PopScrollFrame,
            opaque_rect(100.0, 0.0, 10.0, 10.0), // merely TOUCHES the clip edge
            opaque_rect(90.0, 90.0, 40.0, 40.0), // genuinely overlaps
            DisplayListItem::PushClip {
                // state-management → skipped
                bounds: wlr(0.0, 0.0, 100.0, 100.0),
                border_radius: BorderRadius::default(),
            },
        ]);
        let r = overlay_rects_after_frame(&list, 1, &clip);
        assert_eq!(r.len(), 1, "only the strictly-overlapping item, got {r:?}");
        assert_eq!(r[0].origin.x, 90.0);
        assert_eq!(
            r[0].size.width, 10.0,
            "intersection is clipped to the frame"
        );
        assert_eq!(r[0].size.height, 10.0);
    }

    // ============================== gpu_value_damage =========================

    fn translate(tx: f32, ty: f32) -> ComputedTransform3D {
        ComputedTransform3D {
            m: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [tx, ty, 0.0, 1.0],
            ],
        }
    }
    /// A matrix the compositor resamples through: a frame moved by it is a layer.
    fn scale(by: f32) -> ComputedTransform3D {
        ComputedTransform3D {
            m: [
                [by, 0.0, 0.0, 0.0],
                [0.0, by, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        }
    }
    fn ref_frame(key: usize) -> DisplayListItem {
        DisplayListItem::PushReferenceFrame {
            transform_key: TransformKey { id: key },
            initial_transform: ComputedTransform3D::IDENTITY,
            bounds: wlr(0.0, 0.0, 50.0, 50.0),
        }
    }

    /// A scroll frame whose clip only changed SIZE paints nothing by itself.
    ///
    /// The rasteriser does not clip at a scroll frame - the `PushClip` in
    /// front of an ordinary one does, and damages its own size change as
    /// strips - it only offsets what is inside, and those items carry their
    /// own damage. The page's frame (the viewport's) has no `PushClip` and a
    /// clip as large as the window, so on every resize it damaged the whole
    /// window, where the window's newly exposed strip is all that changed
    /// (and the resize damage already covers it).
    #[test]
    fn a_scroll_frame_that_only_resized_damages_nothing_by_itself() {
        assert!(PaintSwitches::default().dl_diff_refine, "premise: honest (refined) damage");
        let list = |width: f32| {
            dlist(vec![
                push_scroll(1, 0.0, 0.0, width, 300.0),
                opaque_rect(0.0, 0.0, 10.0, 10.0),
                DisplayListItem::PopScrollFrame,
            ])
        };
        let none = ScrollOffsetMap::new();
        let damage = compute_display_list_damage(&list(400.0), &list(440.0), &none, &none)
            .expect("the two lists pair item by item");
        assert!(
            damage.is_empty(),
            "only the frame's clip grew (400 -> 440 wide) and nothing inside moved, yet the \
             damage is {damage:?}"
        );
    }

    /// Damage is consumed in VIEWPORT space, and a GPU value change inside a
    /// scrolled frame repaints pixels the frame moved: a moved reference frame
    /// (a transition, a drag) and a moved or fading scrollbar thumb - a
    /// scroll box's bar on a scrolled PAGE - are painted by the frame's offset
    /// higher than their display-list bounds. Damaged at those bounds, the
    /// band that changed stayed stale and an unchanged one was repainted.
    #[test]
    fn gpu_value_damage_inside_a_scrolled_frame_lands_where_the_frame_paints_it() {
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 100.0, 100.0),
            ref_frame(3),
            DisplayListItem::PopReferenceFrame,
            DisplayListItem::PopScrollFrame,
        ]);
        let mut old_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        old_t.insert(3, ComputedTransform3D::IDENTITY);
        let mut new_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        new_t.insert(3, translate(20.0, 0.0));
        let o: HashMap<usize, f32> = HashMap::new();
        let mut offsets: ScrollOffsetMap = HashMap::new();
        offsets.insert(1, (0.0, 40.0));
        let d = gpu_value_damage(&list, &old_t, &o, &new_t, &o, &offsets);
        assert_eq!(d.rects.len(), 2, "old position + new position: {:?}", d.rects);
        for r in &d.rects {
            assert!(
                (r.origin.y + 40.0).abs() < 0.01,
                "the frame's content (laid out at y=0) is painted at y=-40 by its frame's \
                 offset, the damage is at y={}",
                r.origin.y
            );
        }
        // Unscrolled, it is the display-list position.
        let unscrolled = gpu_value_damage(&list, &old_t, &o, &new_t, &o, &ScrollOffsetMap::new());
        assert!(unscrolled.rects.iter().all(|r| r.origin.y.abs() < 0.01));
    }

    #[test]
    fn gpu_value_damage_unchanged_maps_report_nothing() {
        let list = dlist(vec![ref_frame(3), DisplayListItem::PopReferenceFrame]);
        let mut t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        t.insert(3, translate(1.0, 1.0));
        let mut o: HashMap<usize, f32> = HashMap::new();
        o.insert(4, 0.5);
        let d = gpu_value_damage(&list, &t, &o, &t.clone(), &o.clone(), &ScrollOffsetMap::new());
        assert!(d.rects.is_empty());
        assert!(!d.needs_full);

        let empty_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        let empty_o: HashMap<usize, f32> = HashMap::new();
        let d2 = gpu_value_damage(
            &list,
            &empty_t,
            &empty_o,
            &empty_t,
            &empty_o,
            &ScrollOffsetMap::new(),
        );
        assert!(
            d2.rects.is_empty() && !d2.needs_full,
            "empty maps → no damage"
        );
    }

    #[test]
    fn gpu_value_damage_changed_transform_on_a_reference_frame_damages_both_positions() {
        let list = dlist(vec![ref_frame(3), DisplayListItem::PopReferenceFrame]);
        let mut old_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        old_t.insert(3, ComputedTransform3D::IDENTITY);
        let mut new_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        new_t.insert(3, translate(20.0, 0.0));
        let o: HashMap<usize, f32> = HashMap::new();
        let d = gpu_value_damage(&list, &old_t, &o, &new_t, &o, &ScrollOffsetMap::new());
        // The content extent IS knowable (the frame's items + its own
        // bounds), so a moved frame damages its content at the OLD and the
        // NEW matrix — the previous blanket needs_full made every spring
        // tick a full-frame repaint.
        assert!(!d.needs_full, "affine moves must not full-repaint");
        assert_eq!(d.rects.len(), 2, "old position + new position");
        let dx = (d.rects[1].origin.x - d.rects[0].origin.x).abs();
        assert!(
            (dx - 20.0).abs() < 0.01,
            "the two rects are 20px apart, got {dx}"
        );
    }

    /// `rotate(degrees)` about the point `(cx, cy)` of a frame, as a matrix about the
    /// frame's origin (`x' = x m00 + y m10 + m30`, y down: a positive angle turns clockwise).
    fn turn_about(degrees: f32, cx: f32, cy: f32) -> ComputedTransform3D {
        let (sin, cos) = degrees.to_radians().sin_cos();
        ComputedTransform3D {
            m: [
                [cos, sin, 0.0, 0.0],
                [-sin, cos, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [cx - cx * cos + cy * sin, cy - cx * sin - cy * cos, 0.0, 1.0],
            ],
        }
    }

    /// A spinner's arc (`widgets/spinner.rs` `ring_arc`): three frames in each other - the
    /// arc (key 1), the window (key 2), the body (key 3) - each the 32 x 32 box at (8, 16),
    /// each turning about the box's centre (24, 32), and the body's ink, a fill of the box.
    fn spinner_arc() -> DisplayList {
        let frame = |key: usize| DisplayListItem::PushReferenceFrame {
            transform_key: TransformKey { id: key },
            initial_transform: ComputedTransform3D::IDENTITY,
            bounds: wlr(8.0, 16.0, 32.0, 32.0),
        };
        dlist(vec![
            frame(1),
            frame(2),
            frame(3),
            opaque_rect(8.0, 16.0, 32.0, 32.0),
            DisplayListItem::PopReferenceFrame,
            DisplayListItem::PopReferenceFrame,
            DisplayListItem::PopReferenceFrame,
        ])
    }

    /// The matrices of [`spinner_arc`] turned by `(arc, window, body)` degrees.
    fn spinner_turned(arc: f32, window: f32, body: f32) -> HashMap<usize, ComputedTransform3D> {
        [(1, arc), (2, window), (3, body)]
            .into_iter()
            .map(|(key, degrees)| (key, if degrees == 0.0 { ComputedTransform3D::IDENTITY } else { turn_about(degrees, 16.0, 16.0) }))
            .collect()
    }

    /// How far `r` reaches from the point (24, 32) on either axis.
    fn reach_from_the_centre(r: &LogicalRect) -> f32 {
        let (cx, cy) = (24.0_f32, 32.0_f32);
        (cx - r.origin.x)
            .max(r.origin.x + r.size.width - cx)
            .max(cy - r.origin.y)
            .max(r.origin.y + r.size.height - cy)
    }

    /// The damage of a turning frame that holds turning frames is the box of its content
    /// turned ONCE through all of them, not a box around a box around a box.
    ///
    /// The body stands turned by 45 degrees in the unturned window, and the arc turns from 0
    /// to 45 degrees (the body's box ends up turned by 90: it covers the 32 px box again).
    /// By hand, as distances from the centre (24, 32):
    /// - before (the arc is no frame the renderer composites): the arc's own box, 16; the
    ///   body's corners, turned by 45 degrees onto the axes, 16 x 1.4142 = 22.63, with the
    ///   2.83 the body's composite paints around them: 25.46. The rect: (-1.46, 6.54)
    ///   50.91 x 50.91.
    /// - after: the arc's own corners moved out by 2 on both axes, (18, 18), turned by 45
    ///   degrees onto the axes: 25.46; the body's (0, 22.63) -> (2, 24.63) -> turned:
    ///   (-16.0, 18.83), with its 2.83: 21.66. The box, grown by 1: 26.46. The rect:
    ///   (-2.46, 5.54) 52.91 x 52.91.
    /// Mutation: the frame's extent as a BOX (`extent_with`) through `FrameStack::map`, as
    /// it was: the box around the body, 22.63, moved out by 2 and turned by 45 degrees:
    /// 24.63 x 1.4142 + 1 = 35.83 from the centre, a rect of 71.66 px for a 32 px spinner.
    #[test]
    fn a_turning_frame_that_holds_turning_frames_is_damaged_as_its_content_turned_once() {
        let list = spinner_arc();
        let o: HashMap<usize, f32> = HashMap::new();
        let d = gpu_value_damage(
            &list,
            &spinner_turned(0.0, 0.0, 45.0),
            &o,
            &spinner_turned(45.0, 0.0, 45.0),
            &o,
            &ScrollOffsetMap::new(),
        );
        assert!(!d.needs_full);
        assert_eq!(d.rects.len(), 2, "the arc where it was and where it is: {:?}", d.rects);
        let near = |a: f32, b: f32| (a - b).abs() < 0.02;
        let (before, after) = (reach_from_the_centre(&d.rects[0]), reach_from_the_centre(&d.rects[1]));
        assert!(near(before, 25.456), "before: {before} from the centre, {:?}", d.rects[0]);
        assert!(near(after, 26.456), "after: {after} from the centre, {:?}", d.rects[1]);
        for r in &d.rects {
            assert!(near(r.size.width, r.size.height), "a turn about the centre: a square, {r:?}");
            assert!(near(r.origin.x + r.size.width * 0.5, 24.0) && near(r.origin.y + r.size.height * 0.5, 32.0), "about the centre: {r:?}");
        }
    }

    /// The same nest at the angles of a real animation frame (the spinner's third frame:
    /// the arc at 21.9 degrees, the window unturned, the body at -134), every key changed
    /// from the frame before: no rect reaches further from the centre than the circle the
    /// box's corners sweep (16 x 1.4142 = 22.63) plus what three composited frames paint
    /// past their content (3 x 2 x 1.4142 = 8.49) plus the pixel the box is grown by: 32.11;
    /// the damage of a frame holds the damage of the frames inside it (the same content
    /// through the same matrices); and the arc's rect at these angles reaches 27.27 (by
    /// hand: the body's corner at -89 degrees, (0.39, -22.62), moved out to (-1.61,
    /// -24.62), turned by 21.9 degrees: y = -23.45, with its 2.83: 26.27, grown by 1).
    /// Mutation: the box around the box, as it was: (22.63 + 2) x (cos 21.9 + sin 21.9) + 1
    /// = 24.63 x 1.3007 + 1 = 33.03 - the 66.07 px the spinner's frame damaged.
    #[test]
    fn the_damage_of_a_spinners_arc_stays_within_what_its_three_frames_can_paint() {
        let list = spinner_arc();
        let o: HashMap<usize, f32> = HashMap::new();
        let bound = 16.0 * core::f32::consts::SQRT_2 + 3.0 * 2.0 * core::f32::consts::SQRT_2 + 1.0;
        for (old, new) in [
            ((14.7, 0.0, -134.6), (21.9, 0.0, -134.0)),
            ((0.0, 0.0, 0.0), (45.0, 45.0, 45.0)),
            ((30.0, 60.0, 15.0), (37.0, 75.0, 40.0)),
            ((350.0, 100.0, 45.0), (10.0, 135.0, 80.0)),
        ] {
            let d = gpu_value_damage(
                &list,
                &spinner_turned(old.0, old.1, old.2),
                &o,
                &spinner_turned(new.0, new.1, new.2),
                &o,
                &ScrollOffsetMap::new(),
            );
            assert!(!d.needs_full);
            assert!(d.rects.len() >= 4, "{new:?}: at least two frames turned: {:?}", d.rects);
            for r in &d.rects {
                let reach = reach_from_the_centre(r);
                assert!(reach <= bound + 0.01, "{new:?}: {r:?} reaches {reach} from the centre, past {bound}");
                assert!(reach >= 16.0, "{new:?}: {r:?} holds the box");
            }
            // In list order: the arc (old, new), then the frames inside it that turned.
            let holds = |outer: &LogicalRect, inner: &LogicalRect| {
                outer.origin.x <= inner.origin.x + 0.01
                    && outer.origin.y <= inner.origin.y + 0.01
                    && outer.origin.x + outer.size.width >= inner.origin.x + inner.size.width - 0.01
                    && outer.origin.y + outer.size.height >= inner.origin.y + inner.size.height - 0.01
            };
            for pair in d.rects[2..].chunks(2) {
                assert!(holds(&d.rects[0], &pair[0]), "{new:?}: before: {:?} holds {:?}", d.rects[0], pair[0]);
                assert!(holds(&d.rects[1], &pair[1]), "{new:?}: after: {:?} holds {:?}", d.rects[1], pair[1]);
            }
        }
        let d = gpu_value_damage(
            &list,
            &spinner_turned(14.7, 0.0, -134.6),
            &o,
            &spinner_turned(21.9, 0.0, -134.0),
            &o,
            &ScrollOffsetMap::new(),
        );
        let arc_now = reach_from_the_centre(&d.rects[1]);
        assert!((arc_now - 27.27).abs() < 0.1, "the arc at 21.9 degrees: {arc_now} from the centre (33.03 as a box around a box)");
    }

    #[test]
    fn gpu_value_damage_removed_key_counts_as_changed() {
        let list = dlist(vec![ref_frame(3), DisplayListItem::PopReferenceFrame]);
        let mut old_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        old_t.insert(3, translate(5.0, 5.0));
        let new_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        let o: HashMap<usize, f32> = HashMap::new();
        let d = gpu_value_damage(&list, &old_t, &o, &new_t, &o, &ScrollOffsetMap::new());
        assert!(
            !d.rects.is_empty() || d.needs_full,
            "a key present in old but absent in new is a change (the frame settles to identity, \
             damaging its old offset position)"
        );
        assert!(
            !d.needs_full,
            "the settle is affine — rect damage, not full"
        );
    }

    #[test]
    fn gpu_value_damage_ignores_keys_bound_to_nothing() {
        let list = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        let t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        let mut new_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        new_t.insert(77, translate(1.0, 0.0));
        let old_o: HashMap<usize, f32> = HashMap::new();
        let mut new_o: HashMap<usize, f32> = HashMap::new();
        new_o.insert(88, 0.25);
        let d = gpu_value_damage(&list, &t, &old_o, &new_t, &new_o, &ScrollOffsetMap::new());
        assert!(
            d.rects.is_empty() && !d.needs_full,
            "a key bound to no item cannot damage"
        );
    }

    #[test]
    fn gpu_value_damage_nan_opacity_is_change_but_still_unbound() {
        let list = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        let t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        let mut o: HashMap<usize, f32> = HashMap::new();
        o.insert(1, f32::NAN);
        // NaN != NaN → the key reads as "changed"; nothing binds it, so no damage.
        let d = gpu_value_damage(&list, &t, &o.clone(), &t, &o, &ScrollOffsetMap::new());
        assert!(d.rects.is_empty() && !d.needs_full);
    }

    /// The animation culler's question (`node_groups_on_screen`, USER ruling
    /// 2026-09-30): a node's group inside a scroll frame is on screen while
    /// the frame shows any of it, off screen once scrolled past the clip,
    /// off screen under a fully transparent group and when an enclosing
    /// frame's live transform carries it out of the window.
    #[test]
    fn node_groups_on_screen_follows_clips_transforms_and_transparency() {
        use std::collections::BTreeSet;

        use azul_core::dom::NodeId;

        let node = NodeId::new(7);
        let nodes: BTreeSet<NodeId> = core::iter::once(node).collect();
        let viewport = lr(0.0, 0.0, 400.0, 300.0);
        let none_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        let none_o: HashMap<usize, f32> = HashMap::new();
        let mapped = |items: Vec<DisplayListItem>, group_at: usize| {
            let mut node_mapping = vec![None; items.len()];
            node_mapping[group_at] = Some(node);
            DisplayList {
                items,
                node_mapping,
                ..Default::default()
            }
        };

        let in_scroller = mapped(
            vec![
                push_scroll(1, 0.0, 0.0, 100.0, 100.0),
                ref_frame(3),
                opaque_rect(0.0, 0.0, 50.0, 50.0),
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopScrollFrame,
            ],
            1,
        );
        let scrolled_to = |dy: f32| {
            let mut offsets: ScrollOffsetMap = HashMap::new();
            offsets.insert(1, (0.0, dy));
            node_groups_on_screen(&in_scroller, &offsets, &none_t, &none_o, viewport, &nodes)
                .get(&node)
                .copied()
        };
        assert_eq!(scrolled_to(0.0), Some(true), "unscrolled, the group shows");
        assert_eq!(
            scrolled_to(40.0),
            Some(true),
            "scrolled 40px, its bottom 10px still show"
        );
        assert_eq!(
            scrolled_to(60.0),
            Some(false),
            "scrolled 60px, all 50px of it are above the clip"
        );

        let under_transparent = mapped(
            vec![
                DisplayListItem::PushOpacity {
                    bounds: wlr(0.0, 0.0, 100.0, 100.0),
                    opacity: 0.0,
                    opacity_key: None,
                    mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
                },
                ref_frame(3),
                opaque_rect(0.0, 0.0, 50.0, 50.0),
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopOpacity,
            ],
            1,
        );
        assert_eq!(
            node_groups_on_screen(
                &under_transparent,
                &ScrollOffsetMap::new(),
                &none_t,
                &none_o,
                viewport,
                &nodes
            )
            .get(&node)
            .copied(),
            Some(false),
            "an opacity-0 ancestor hides the group"
        );

        let carried_away = mapped(
            vec![
                ref_frame(9),
                ref_frame(3),
                opaque_rect(0.0, 0.0, 50.0, 50.0),
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopReferenceFrame,
            ],
            1,
        );
        let mut outer: HashMap<usize, ComputedTransform3D> = HashMap::new();
        outer.insert(9, translate(1000.0, 0.0));
        assert_eq!(
            node_groups_on_screen(
                &carried_away,
                &ScrollOffsetMap::new(),
                &outer,
                &none_o,
                viewport,
                &nodes
            )
            .get(&node)
            .copied(),
            Some(false),
            "an enclosing frame moved 1000px right carries the group out of a 400px window"
        );
        assert_eq!(
            node_groups_on_screen(
                &carried_away,
                &ScrollOffsetMap::new(),
                &none_t,
                &none_o,
                viewport,
                &nodes
            )
            .get(&node)
            .copied(),
            Some(true),
            "harness: unmoved, the same group shows"
        );
    }

    /// A list with a frosted box is painted through layers only while the box shows: not when
    /// it is scrolled past the clip, under the window, or carried away by a live transform.
    /// Mutation: `full_repaint_needs_layers` in its place answers yes for all of them.
    #[test]
    fn a_frosted_box_needs_the_layers_only_while_it_shows() {
        use azul_css::props::{basic::length::PercentageValue, style::filter::StyleFilter};
        let frosted = |x: f32, y: f32| {
            vec![
                DisplayListItem::PushBackdropFilter {
                    bounds: wlr(x, y, 50.0, 50.0),
                    filters: vec![StyleFilter::Invert(PercentageValue::new(100.0))],
                },
                DisplayListItem::PopBackdropFilter,
            ]
        };
        let list = |items: Vec<DisplayListItem>| DisplayList { items, ..Default::default() };
        let window = LogicalSize::new(400.0, 300.0);
        let (still, unmoved) = (ScrollOffsetMap::new(), HashMap::new());
        let needs = |l: &DisplayList| frame_needs_layers(l, &still, &unmoved, window);

        assert!(needs(&list(frosted(10.0, 10.0))));
        assert!(!needs(&list(frosted(10.0, 310.0))), "under the window");
        assert!(needs(&list(frosted(10.0, 299.5))), "half a pixel of it shows");
        assert!(!needs(&list(vec![opaque_rect(0.0, 0.0, 50.0, 50.0)])));

        let mut items = vec![push_scroll(1, 0.0, 0.0, 100.0, 100.0)];
        items.extend(frosted(0.0, 500.0));
        items.push(DisplayListItem::PopScrollFrame);
        // After the frame is closed, its offset moves nothing.
        items.push(opaque_rect(0.0, 0.0, 50.0, 50.0));
        let in_scroller = list(items);
        let scrolled = |dy: f32| {
            let mut offsets = ScrollOffsetMap::new();
            offsets.insert(1, (0.0, dy));
            frame_needs_layers(&in_scroller, &offsets, &unmoved, window)
        };
        assert!(!scrolled(0.0), "inside the window's height, past the scroller's");
        assert!(!scrolled(390.0));
        assert!(scrolled(420.0));
        assert!(!scrolled(560.0), "above the clip");

        let mut items = vec![ref_frame(9)];
        items.extend(frosted(10.0, 10.0));
        items.push(DisplayListItem::PopReferenceFrame);
        let moved = list(items);
        assert!(needs(&moved));
        let mut away: HashMap<usize, ComputedTransform3D> = HashMap::new();
        away.insert(9, translate(1000.0, 0.0));
        assert!(!frame_needs_layers(&moved, &still, &away, window));
    }

    /// The shadow of a frosted card, or a page longer than the wrapper that filters it, belongs to
    /// the group while the box itself is still outside: both ways of painting would show it
    /// differently, and it would change in the frame the box comes in.
    /// Mutation: the group's box alone answers no.
    #[test]
    fn what_a_group_paints_outside_its_box_shows_it() {
        use azul_css::props::{basic::length::PercentageValue, style::filter::StyleFilter};
        let (still, unmoved) = (ScrollOffsetMap::new(), HashMap::new());
        let window = LogicalSize::new(400.0, 300.0);
        // The box is above the window; `inside` is what the group paints, `behind` what follows it.
        let needs = |inside: DisplayListItem, behind: DisplayListItem| {
            let items = vec![
                DisplayListItem::PushBackdropFilter {
                    bounds: wlr(10.0, -100.0, 50.0, 50.0),
                    filters: vec![StyleFilter::Invert(PercentageValue::new(100.0))],
                },
                inside,
                DisplayListItem::PopBackdropFilter,
                behind,
            ];
            frame_needs_layers(&DisplayList { items, ..Default::default() }, &still, &unmoved, window)
        };
        let (outside, on_the_page) = (opaque_rect(10.0, -100.0, 50.0, 50.0), opaque_rect(10.0, 10.0, 50.0, 50.0));
        assert!(!needs(outside.clone(), on_the_page.clone()), "the page behind the group is none of it");
        assert!(needs(opaque_rect(10.0, -100.0, 50.0, 120.0), on_the_page), "its content reaches into the window");
        assert!(!needs(opaque_rect(10.0, -100.0, 50.0, 60.0), outside), "and here it does not");
    }

    // ============================== display list diffing =====================

    #[test]
    fn display_lists_visually_equal_basics() {
        let a = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        let b = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        assert!(
            display_lists_visually_equal(&dlist(vec![]), &dlist(vec![])),
            "empty == empty"
        );
        assert!(display_lists_visually_equal(&a, &b));
        assert!(
            !display_lists_visually_equal(&a, &dlist(vec![])),
            "length differs"
        );
        let c = dlist(vec![rect_item(
            0.0,
            0.0,
            10.0,
            10.0,
            ColorU {
                r: 9,
                g: 9,
                b: 9,
                a: 255,
            },
        )]);
        assert!(!display_lists_visually_equal(&a, &c), "colour differs");
        let d = dlist(vec![DisplayListItem::PopClip]);
        assert!(
            !display_lists_visually_equal(&a, &d),
            "discriminant differs"
        );
    }

    /// DETECTOR for a bug class, not for one widget.
    ///
    /// Reported against the slider: dragging it left a trail of blue thumbs on
    /// the grey track, each the thumb's previous position, never repainted. The
    /// slider is not special — anything that repositions a child by a layout
    /// property is exposed the same way. The diff can notice an item at its NEW
    /// rect and forget the OLD one, and what you see is stale paint that reads
    /// as a rendering glitch rather than a damage bug.
    ///
    /// The invariant, stated once so every future mover inherits it:
    ///
    ///   when an item moves, the damage must cover every pixel it left and
    ///   every pixel it newly covers.
    ///
    /// Missing what it left is the trail. Missing what it newly covers is an
    /// element that never appears. Same defect, two symptoms, one assertion.
    /// A flat fill paints the pixels its old and new rect share alike, so
    /// those need no repaint; a move past its own size leaves no shared
    /// pixels, and both rects are covered whole.
    #[test]
    fn a_moved_item_damages_the_pixels_it_vacated() {
        let off = ScrollOffsetMap::new();

        // Sweep a range of distances: a mover that overlaps its old position
        // can be covered by a single sloppy rect and hide the bug, so include
        // clearly disjoint moves too.
        for delta in [4.0_f32, 16.0, 64.0, 150.0] {
            let a = dlist(vec![opaque_rect(0.0, 0.0, 16.0, 16.0)]);
            let b = dlist(vec![opaque_rect(delta, 0.0, 16.0, 16.0)]);
            let d = compute_display_list_damage(&a, &b, &off, &off)
                .expect("a pure move is not a structural change");

            let covers = |x: f32, y: f32, w: f32, h: f32| {
                let (x1, y1) = (x + w, y + h);
                d.iter().any(|r| {
                    r.origin.x <= x + 0.01
                        && r.origin.y <= y + 0.01
                        && r.origin.x + r.size.width + 0.01 >= x1
                        && r.origin.y + r.size.height + 0.01 >= y1
                })
            };

            // Old rect 0..16, new rect delta..delta+16 (same row).
            let arrived_from = delta.max(16.0);
            assert!(
                covers(arrived_from, 0.0, delta + 16.0 - arrived_from, 16.0),
                "delta={delta}: damage misses the pixels the item newly covers, so it would never \
                 appear there. damage={d:?}"
            );
            assert!(
                covers(0.0, 0.0, delta.min(16.0), 16.0),
                "delta={delta}: damage misses the pixels the item VACATED. The old paint stays on \
                 screen — this is the slider's trail of blue thumbs on the grey track, and it is \
                 a property of the damage diff, not of the slider. damage={d:?}"
            );
        }
    }

    #[test]
    fn damage_diff_windows_a_structural_change() {
        // A structural change used to bail to a FULL repaint; it now damages
        // the changed window (here: the removed rect's own area).
        let off = ScrollOffsetMap::new();
        let a = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        let d = compute_display_list_damage(&a, &dlist(vec![]), &off, &off)
            .expect("a removed item damages its area, not the full frame");
        assert_eq!(d.len(), 1);
        assert!((d[0].size.width - 10.0).abs() < 0.5 && (d[0].size.height - 10.0).abs() < 0.5);
        let b = dlist(vec![DisplayListItem::PopClip]);
        let d = compute_display_list_damage(&a, &b, &off, &off)
            .expect("a replaced item damages its area");
        assert_eq!(
            d.len(),
            1,
            "the boundless PopClip contributes no rect of its own"
        );
        // A change with NO bounds-carrying item anywhere in the window stays
        // a full repaint — conservative, never "no damage".
        let c = dlist(vec![DisplayListItem::PopClip]);
        let e = dlist(vec![DisplayListItem::PopScrollFrame]);
        assert!(compute_display_list_damage(&c, &e, &off, &off).is_none());
    }

    #[test]
    fn damage_diff_of_identical_lists_is_empty() {
        let off = ScrollOffsetMap::new();
        let a = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        let b = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        let d = compute_display_list_damage(&a, &b, &off, &off).expect("no structural change");
        assert!(d.is_empty(), "identical frames damage nothing");
        let e = compute_display_list_damage(&dlist(vec![]), &dlist(vec![]), &off, &off);
        assert_eq!(
            e.map(|v| v.len()),
            Some(0),
            "two empty lists are comparable"
        );
    }

    #[test]
    fn damage_diff_covers_a_colour_change() {
        let off = ScrollOffsetMap::new();
        let a = dlist(vec![opaque_rect(10.0, 10.0, 20.0, 20.0)]);
        let b = dlist(vec![rect_item(
            10.0,
            10.0,
            20.0,
            20.0,
            ColorU {
                r: 1,
                g: 1,
                b: 1,
                a: 255,
            },
        )]);
        let d = compute_display_list_damage(&a, &b, &off, &off).unwrap();
        assert_eq!(d.len(), 1, "old + new bounds coincide → one coalesced rect");
        assert_eq!(d[0].origin.x, 10.0);
        assert_eq!(d[0].size.width, 20.0);
    }

    #[test]
    fn damage_diff_projects_scroll_offsets_into_viewport_space() {
        // The item lives at content y = 100 inside frame 1. Old offset 0, new
        // offset 50 → its pixels were at y=100 and will be at y=50.
        let mut old_off = ScrollOffsetMap::new();
        old_off.insert(1, (0.0, 0.0));
        let mut new_off = ScrollOffsetMap::new();
        new_off.insert(1, (0.0, 50.0));
        let old = dlist(vec![
            push_scroll(1, 0.0, 0.0, 100.0, 100.0),
            opaque_rect(0.0, 100.0, 10.0, 10.0),
            DisplayListItem::PopScrollFrame,
        ]);
        let new = dlist(vec![
            push_scroll(1, 0.0, 0.0, 100.0, 100.0),
            rect_item(
                0.0,
                100.0,
                10.0,
                10.0,
                ColorU {
                    r: 7,
                    g: 7,
                    b: 7,
                    a: 255,
                },
            ),
            DisplayListItem::PopScrollFrame,
        ]);
        let d = compute_display_list_damage(&old, &new, &old_off, &new_off).unwrap();
        assert_eq!(
            d.len(),
            2,
            "old and new positions are 40px apart → no merge, got {d:?}"
        );
        let ys: Vec<f32> = d.iter().map(|r| r.origin.y).collect();
        assert!(
            ys.contains(&100.0),
            "old pixels at y=100 (offset 0), got {ys:?}"
        );
        assert!(
            ys.contains(&50.0),
            "new pixels at y=50 (offset 50), got {ys:?}"
        );
    }

    // ============================== window_value_damage ======================

    /// The values of a window with the transforms `t` bound under their key ids.
    fn values_of(t: &[(usize, ComputedTransform3D)]) -> WindowGpuValues {
        WindowGpuValues {
            transforms: t.iter().copied().collect(),
            ..WindowGpuValues::default()
        }
    }
    fn view_item(child: u32, x: f32, y: f32, w: f32, h: f32, content_offset: (f32, f32)) -> DisplayListItem {
        DisplayListItem::VirtualView {
            child_dom_id: DomId { inner: child as usize },
            bounds: wlr(x, y, w, h),
            clip_rect: wlr(x, y, w, h),
            content_offset: LogicalPosition::new(content_offset.0, content_offset.1),
        }
    }
    /// A reference frame of `key` around `inner`, its box at (x, y) w x h.
    fn frame_around(key: usize, (x, y, w, h): (f32, f32, f32, f32), inner: DisplayListItem) -> Vec<DisplayListItem> {
        vec![
            DisplayListItem::PushReferenceFrame {
                transform_key: TransformKey { id: key },
                initial_transform: ComputedTransform3D::IDENTITY,
                bounds: wlr(x, y, w, h),
            },
            inner,
            DisplayListItem::PopReferenceFrame,
        ]
    }
    fn views_of(lists: Vec<(u32, DisplayList)>) -> BTreeMap<DomId, Arc<DisplayList>> {
        lists
            .into_iter()
            .map(|(id, list)| (DomId { inner: id as usize }, Arc::new(list)))
            .collect()
    }

    /// A node of a view's list is bound to a key in the VIEW's cache; the window's list holds
    /// one `VirtualView` item that stays the same while the value moves. The change is
    /// damaged where the view paints the child: the child's rects at the item's origin.
    #[test]
    fn a_value_moved_inside_a_view_damages_the_view_where_it_paints_the_content() {
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 300.0, 200.0, (0.0, 0.0))]);
        let child = dlist(frame_around(3, (10.0, 10.0, 40.0, 30.0), rect_item(10.0, 10.0, 40.0, 30.0, ColorU { r: 255, g: 0, b: 0, a: 255 })));
        let views = views_of(vec![(1, child)]);
        let old = values_of(&[(3, ComputedTransform3D::IDENTITY)]);
        let new = values_of(&[(3, translate(40.0, 20.0))]);

        let d = window_value_damage(&parent, &views, &old, &new, &ScrollOffsetMap::new());

        assert!(!d.needs_full, "an affine move of a view's node is no full repaint");
        // The content (10, 10, 40, 30) in the child, at the old and the new matrix, at the
        // item's origin (50, 40).
        let covers = |r: &LogicalRect, x: f32, y: f32, w: f32, h: f32| {
            r.origin.x <= x + 0.01
                && r.origin.y <= y + 0.01
                && r.origin.x + r.size.width >= x + w - 0.01
                && r.origin.y + r.size.height >= y + h - 0.01
        };
        assert!(
            d.rects.iter().any(|r| covers(r, 60.0, 50.0, 40.0, 30.0)),
            "the old place on screen: {:?}",
            d.rects
        );
        assert!(
            d.rects.iter().any(|r| covers(r, 100.0, 70.0, 40.0, 30.0)),
            "the new place on screen: {:?}",
            d.rects
        );
        for r in &d.rects {
            assert!(
                r.origin.x >= 50.0 - 0.01 && r.origin.y >= 40.0 - 0.01
                    && r.origin.x + r.size.width <= 350.0 + 0.01
                    && r.origin.y + r.size.height <= 240.0 + 0.01,
                "inside the view's box: {r:?}"
            );
        }
    }

    /// How many list items the damage producers read for one window (the host list holds one view
    /// whose list holds `n` frames, each around a rect), after the lists' indexes are built.
    fn items_read_for_a_value(n: usize, moved_key: usize) -> (u64, usize, usize) {
        let mut child_items = Vec::new();
        for k in 0..n {
            child_items.extend(frame_around(
                100 + k,
                (0.0, k as f32, 10.0, 10.0),
                rect_item(0.0, k as f32, 10.0, 10.0, ColorU { r: 255, g: 0, b: 0, a: 255 }),
            ));
        }
        let parent = dlist(vec![view_item(1, 0.0, 0.0, 300.0, 200.0, (0.0, 0.0))]);
        let child = dlist(child_items);
        let (parent_len, child_len) = (parent.items.len(), child.items.len());
        let views = views_of(vec![(1, child)]);
        let keys: Vec<usize> = (0..n).map(|k| 100 + k).collect();
        let at = |dx: f32| {
            let mut t: Vec<(usize, ComputedTransform3D)> =
                keys.iter().map(|k| (*k, ComputedTransform3D::IDENTITY)).collect();
            t.push((999, translate(dx, 0.0)));
            if let Some(slot) = t.iter_mut().find(|(k, _)| *k == moved_key) {
                slot.1 = translate(dx, 0.0);
            }
            values_of(&t)
        };
        let (old, new) = (at(0.0), at(25.0));
        // The first ask builds the indexes of the lists: one read of each.
        let _ = window_value_damage(&parent, &views, &old, &new, &ScrollOffsetMap::new());
        let again = window_value_damage(&parent, &views, &old, &new, &ScrollOffsetMap::new());
        (again.scanned_items, parent_len, child_len)
    }

    /// A value that changed under a key a list does not bind changes none of its pixels: the
    /// list is not walked. A bound one is walked once, with the host list that places the view -
    /// and the reads grow with the list, not with its frames or the asks.
    #[test]
    fn a_changed_value_walks_only_the_lists_that_bind_its_key() {
        // A key no list binds: nothing is read.
        let (read, _, _) = items_read_for_a_value(50, 999_999);
        assert_eq!(read, 0, "no list binds the key that moved");
        // A frame of the view's list moves: the view's list is walked once, and the host list once
        // to place what it found.
        let (small, parent_len, child_len) = items_read_for_a_value(50, 103);
        assert_eq!(small, (parent_len + child_len) as u64, "each list once");
        let (large, parent_len, child_len) = items_read_for_a_value(200, 103);
        assert_eq!(large, (parent_len + child_len) as u64, "each list once");
        assert!(large < 6 * small, "the reads grow with the list: {small} then {large}");
    }

    /// A fading background colour is a value of its key: a list that binds no rect to the key that
    /// changed reads no item; one that does reads itself once and damages the rect.
    #[test]
    fn a_colour_that_changed_under_a_key_the_list_does_not_bind_reads_no_item() {
        use azul_core::resources::ColorKey;
        let mut l = dlist((0..40).map(|k| rect_item(0.0, k as f32, 5.0, 5.0, ColorU { r: 255, g: 0, b: 0, a: 255 })).collect());
        let green = ColorU { r: 0, g: 255, b: 0, a: 255 };
        let red = ColorU { r: 255, g: 0, b: 0, a: 255 };
        let (old, new) = (HashMap::from([(7usize, red)]), HashMap::from([(7usize, green)]));
        let no_frames = HashMap::new();
        let scrolls = ScrollOffsetMap::new();
        let _ = l.frame_index();
        let d = color_value_damage(&l, &old, &new, &no_frames, &scrolls);
        assert_eq!(d.scanned_items, 0, "nothing of the list is bound to key 7");
        assert!(d.rects.is_empty() && !d.needs_full);
        // Bind the rect at 3 to the key: the list is read once and the rect is damaged.
        l.color_bindings = vec![None; 40];
        l.color_bindings[3] = Some(ColorKey { id: 7 });
        l.frame_index.clear();
        let _ = l.frame_index();
        let d = color_value_damage(&l, &old, &new, &no_frames, &scrolls);
        assert_eq!(d.scanned_items, 40, "the bound list is read once");
        assert_eq!(d.rects.len(), 1, "{d:?}");
    }

    /// The content of a view that was panned sits at its materialized window's offset: the
    /// rasteriser paints the child at `bounds.origin + content_offset`.
    #[test]
    fn the_damage_inside_a_panned_view_follows_the_content_offset() {
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 300.0, 200.0, (-30.0, -10.0))]);
        let child = dlist(frame_around(3, (100.0, 100.0, 40.0, 30.0), rect_item(100.0, 100.0, 40.0, 30.0, ColorU { r: 255, g: 0, b: 0, a: 255 })));
        let views = views_of(vec![(1, child)]);
        let old = values_of(&[(3, ComputedTransform3D::IDENTITY)]);
        let new = values_of(&[(3, translate(10.0, 0.0))]);

        let d = window_value_damage(&parent, &views, &old, &new, &ScrollOffsetMap::new());

        // (100, 100) in the child is at (50 - 30 + 100, 40 - 10 + 100) = (120, 130).
        let old_rect = d.rects.iter().find(|r| (r.origin.x - 120.0).abs() < 0.01);
        let new_rect = d.rects.iter().find(|r| (r.origin.x - 130.0).abs() < 0.01);
        assert!(
            old_rect.is_some() && new_rect.is_some(),
            "the content is painted at origin + content offset: {:?}",
            d.rects
        );
        assert!(d.rects.iter().all(|r| (r.origin.y - 130.0).abs() < 0.01), "{:?}", d.rects);
    }

    /// A change the view clips away is not this view's pixels.
    #[test]
    fn the_damage_inside_a_view_is_cut_to_the_views_box() {
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 100.0, 60.0, (0.0, 0.0))]);
        // The node is far below the box.
        let child = dlist(frame_around(3, (0.0, 500.0, 40.0, 30.0), rect_item(0.0, 500.0, 40.0, 30.0, ColorU { r: 255, g: 0, b: 0, a: 255 })));
        let views = views_of(vec![(1, child)]);
        let d = window_value_damage(
            &parent,
            &views,
            &values_of(&[(3, ComputedTransform3D::IDENTITY)]),
            &values_of(&[(3, translate(10.0, 0.0))]),
            &ScrollOffsetMap::new(),
        );
        assert!(d.rects.is_empty() && !d.needs_full, "nothing to repaint in the box: {:?}", d.rects);
    }

    /// A matrix whose image is no rect cannot be placed: the whole view repaints - not the
    /// whole window.
    #[test]
    fn a_perspective_matrix_inside_a_view_damages_the_views_box() {
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 300.0, 200.0, (0.0, 0.0))]);
        let child = dlist(frame_around(3, (10.0, 10.0, 40.0, 30.0), opaque_rect(10.0, 10.0, 40.0, 30.0)));
        let views = views_of(vec![(1, child)]);
        let mut tilted = ComputedTransform3D::IDENTITY;
        tilted.m[0][3] = 0.01;
        let d = window_value_damage(
            &parent,
            &views,
            &values_of(&[(3, ComputedTransform3D::IDENTITY)]),
            &values_of(&[(3, tilted)]),
            &ScrollOffsetMap::new(),
        );
        assert!(!d.needs_full, "a child's matrix is the view's business");
        assert_eq!(d.rects.len(), 1, "{:?}", d.rects);
        assert_eq!(
            (d.rects[0].origin.x, d.rects[0].origin.y, d.rects[0].size.width, d.rects[0].size.height),
            (50.0, 40.0, 300.0, 200.0),
            "the view's box"
        );
    }

    /// Nothing moved, nothing to damage - the idle frame stays idle; and a key bound in no
    /// list of the window cannot affect its pixels.
    #[test]
    fn unchanged_values_and_unbound_keys_damage_nothing() {
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 300.0, 200.0, (0.0, 0.0))]);
        let child = dlist(frame_around(3, (10.0, 10.0, 40.0, 30.0), opaque_rect(10.0, 10.0, 40.0, 30.0)));
        let views = views_of(vec![(1, child)]);
        let same = values_of(&[(3, translate(5.0, 5.0))]);
        let d = window_value_damage(&parent, &views, &same, &same.clone(), &ScrollOffsetMap::new());
        assert!(d.rects.is_empty() && !d.needs_full);

        let d = window_value_damage(
            &parent,
            &views,
            &values_of(&[(3, translate(5.0, 5.0)), (99, translate(0.0, 0.0))]),
            &values_of(&[(3, translate(5.0, 5.0)), (99, translate(30.0, 0.0))]),
            &ScrollOffsetMap::new(),
        );
        assert!(d.rects.is_empty() && !d.needs_full, "key 99 is bound nowhere: {:?}", d.rects);
    }

    /// The view paints through the frames around its item: inside a scrolled box and inside
    /// a scaled frame the damage is where the view is painted, not where it is laid out.
    #[test]
    fn the_damage_inside_a_view_goes_through_the_frames_around_the_view() {
        let child = dlist(frame_around(3, (0.0, 0.0, 40.0, 30.0), rect_item(0.0, 0.0, 40.0, 30.0, ColorU { r: 255, g: 0, b: 0, a: 255 })));
        let views = views_of(vec![(1, child)]);
        let old = values_of(&[(3, ComputedTransform3D::IDENTITY)]);
        let new = values_of(&[(3, translate(20.0, 0.0))]);

        // A scroll box scrolled by 40 px: the view's content box at y = 140 is painted at y = 100.
        let scrolled = dlist(vec![
            push_scroll(7, 0.0, 0.0, 400.0, 300.0),
            view_item(1, 50.0, 140.0, 300.0, 100.0, (0.0, 0.0)),
            DisplayListItem::PopScrollFrame,
        ]);
        let mut offsets: ScrollOffsetMap = HashMap::new();
        offsets.insert(7, (0.0, 40.0));
        let d = window_value_damage(&scrolled, &views, &old, &new, &offsets);
        assert!(
            !d.rects.is_empty() && d.rects.iter().all(|r| (r.origin.y - 100.0).abs() < 0.01),
            "the scroll box moves the view up: {:?}",
            d.rects
        );

        // A frame that scales its content by two about its origin (0, 0): the view's content
        // lands at twice the offset, twice the size.
        let scaled = dlist(frame_around(9, (0.0, 0.0, 400.0, 300.0), view_item(1, 50.0, 40.0, 300.0, 200.0, (0.0, 0.0))));
        let old = WindowGpuValues { transforms: [(3, ComputedTransform3D::IDENTITY), (9, scale(2.0))].into_iter().collect(), ..WindowGpuValues::default() };
        let new = WindowGpuValues { transforms: [(3, translate(20.0, 0.0)), (9, scale(2.0))].into_iter().collect(), ..WindowGpuValues::default() };
        let d = window_value_damage(&scaled, &views, &old, &new, &ScrollOffsetMap::new());
        assert!(!d.needs_full);
        // The old place is 80 x 60 @ (100, 80). Through the scaled frame 9 the rect grows by
        // what the resampling paints past the image (A1-64, `FrameStack::map`): 2 px in the
        // frame's space, x 2 by its scale, + 1 px where it lands = 5 px a side:
        // (100 - 5, 80 - 5) 80 + 10 x 60 + 10. Frame 3 only moves: a move grows nothing.
        // (The test asked the bare image, 80 x 60 @ (100, 80).)
        assert!(
            d.rects.iter().any(|r| (r.origin.x - 95.0).abs() < 0.01
                && (r.origin.y - 75.0).abs() < 0.01
                && (r.size.width - 90.0).abs() < 0.01
                && (r.size.height - 70.0).abs() < 0.01),
            "the old place, scaled: {:?}",
            d.rects
        );
    }

    /// A view inside a view: the inner one's value reaches the screen through both boxes.
    #[test]
    fn a_value_inside_a_view_inside_a_view_is_damaged_through_both() {
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 300.0, 200.0, (0.0, 0.0))]);
        let middle = dlist(vec![view_item(2, 20.0, 10.0, 200.0, 100.0, (0.0, 0.0))]);
        let inner = dlist(frame_around(3, (5.0, 5.0, 40.0, 30.0), rect_item(5.0, 5.0, 40.0, 30.0, ColorU { r: 255, g: 0, b: 0, a: 255 })));
        let views = views_of(vec![(1, middle), (2, inner)]);
        let d = window_value_damage(
            &parent,
            &views,
            &values_of(&[(3, ComputedTransform3D::IDENTITY)]),
            &values_of(&[(3, translate(10.0, 0.0))]),
            &ScrollOffsetMap::new(),
        );
        // (5, 5) in the inner view is at (50 + 20 + 5, 40 + 10 + 5) = (75, 55).
        assert!(
            d.rects.iter().any(|r| (r.origin.x - 75.0).abs() < 0.01 && (r.origin.y - 55.0).abs() < 0.01),
            "{:?}",
            d.rects
        );
    }

    // ============================== compute_virtual_view_damage ==============

    #[test]
    fn virtual_view_damage_without_virtual_views_is_empty() {
        let unscrolled = ScrollOffsetMap::default();
        let parent = dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]);
        let cur: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        let prev: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        assert!(compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled).is_empty());
    }

    #[test]
    fn virtual_view_damage_tracks_child_dom_changes() {
        let unscrolled = ScrollOffsetMap::default();
        let dom = DomId { inner: 1 };
        let parent = dlist(vec![DisplayListItem::VirtualView {
            child_dom_id: dom,
            bounds: wlr(5.0, 6.0, 40.0, 30.0),
            clip_rect: wlr(5.0, 6.0, 40.0, 30.0),
            content_offset: Default::default(),
        }]);
        let shared = Arc::new(dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]));
        let equal_but_distinct = Arc::new(dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]));
        let different = Arc::new(dlist(vec![opaque_rect(0.0, 0.0, 99.0, 99.0)]));

        let mut cur: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        let mut prev: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();

        // Same Arc → cheap pointer fast-path → no damage.
        cur.insert(dom, Arc::clone(&shared));
        prev.insert(dom, Arc::clone(&shared));
        assert!(compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled).is_empty());

        // Distinct Arcs, identical content → still no damage.
        cur.insert(dom, Arc::clone(&equal_but_distinct));
        assert!(compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled).is_empty());

        // Content actually changed → damage the VirtualView's on-screen bounds.
        cur.insert(dom, Arc::clone(&different));
        let d = compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].origin.x, 5.0);
        assert_eq!(d[0].size.width, 40.0);

        // Newly present child (absent last frame) counts as changed.
        prev.remove(&dom);
        assert_eq!(compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled).len(), 1);

        // Absent in both → nothing to draw, nothing to damage.
        cur.remove(&dom);
        assert!(compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled).is_empty());
    }

    /// A BLINKING CARET MUST NOT REPAINT THE DOCUMENT.
    ///
    /// AzWriter's document body is a `VirtualView`, and the caret lives inside
    /// that child DOM. Measured on X11/CPU before this rule existed, with the
    /// window otherwise completely idle:
    ///
    ///     [X11 cpu present] total=45.72ms | render=29.90ms blit=15.65ms ...
    ///
    /// every 1200 ms - the caret-blink interval - because ANY difference in the
    /// child display list damaged the VirtualView's whole on-screen box. The
    /// item diff the parent list already gets was never run on the child, so a
    /// 2x18 caret cost a full-window re-raster AND a full-window swizzle +
    /// XPutImage.
    ///
    /// The rule: damage what CHANGED inside the view, translated into parent
    /// space and clipped to the view - never the whole view because something
    /// in it moved.
    #[test]
    fn a_caret_blink_inside_a_virtual_view_damages_the_caret_not_the_view() {
        let unscrolled = ScrollOffsetMap::default();
        let dom = DomId { inner: 1 };
        // A document viewport the size of a real window body.
        let parent = dlist(vec![DisplayListItem::VirtualView {
            child_dom_id: dom,
            bounds: wlr(10.0, 20.0, 1200.0, 900.0),
            clip_rect: wlr(10.0, 20.0, 1200.0, 900.0),
            content_offset: Default::default(),
        }]);

        // Two frames of the child: identical except the caret, which is on in
        // one and off in the other. Same item count - this is a blink, not a
        // structural change.
        let caret_on = Arc::new(dlist(vec![
            opaque_rect(0.0, 0.0, 1200.0, 40.0),
            opaque_rect(300.0, 400.0, 2.0, 18.0),
        ]));
        let caret_off = Arc::new(dlist(vec![
            opaque_rect(0.0, 0.0, 1200.0, 40.0),
            rect_item(
                300.0,
                400.0,
                2.0,
                18.0,
                ColorU {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 255,
                },
            ),
        ]));

        let mut cur: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        let mut prev: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        prev.insert(dom, Arc::clone(&caret_on));
        cur.insert(dom, Arc::clone(&caret_off));

        let d = compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled);
        assert!(
            !d.is_empty(),
            "the caret DID change - something must repaint"
        );

        let view_area = 1200.0 * 900.0;
        let damaged: f32 = d.iter().map(|r| r.size.width * r.size.height).sum();
        assert!(
            damaged < view_area * 0.01,
            "a 2x18 caret must not damage the document: {damaged}px of {view_area}px in {d:?}"
        );

        // ...and it must be damaged where it actually IS on screen: the child
        // list is 0-relative, the view sits at (10, 20).
        let caret = d[0];
        assert!(
            (caret.origin.x - 310.0).abs() < 2.0 && (caret.origin.y - 420.0).abs() < 2.0,
            "caret damage must be translated into parent space, got {caret:?}"
        );
    }

    /// The precise path must not leak damage outside the view. A child item
    /// that changed while scrolled out of sight is behind the view's clip, so
    /// repainting its position would dirty a neighbour's pixels.
    #[test]
    fn virtual_view_damage_is_clipped_to_the_view() {
        let unscrolled = ScrollOffsetMap::default();
        let dom = DomId { inner: 1 };
        let parent = dlist(vec![DisplayListItem::VirtualView {
            child_dom_id: dom,
            bounds: wlr(0.0, 0.0, 100.0, 50.0),
            clip_rect: wlr(0.0, 0.0, 100.0, 50.0),
            content_offset: Default::default(),
        }]);
        let a = Arc::new(dlist(vec![
            opaque_rect(0.0, 0.0, 10.0, 10.0),
            opaque_rect(0.0, 400.0, 10.0, 10.0),
        ]));
        let b = Arc::new(dlist(vec![
            opaque_rect(0.0, 0.0, 10.0, 10.0),
            opaque_rect(0.0, 400.0, 99.0, 10.0),
        ]));
        let mut cur: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        let mut prev: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        prev.insert(dom, Arc::clone(&a));
        cur.insert(dom, Arc::clone(&b));

        for r in compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled) {
            assert!(
                r.origin.x >= 0.0
                    && r.origin.y >= 0.0
                    && r.origin.x + r.size.width <= 100.0
                    && r.origin.y + r.size.height <= 50.0,
                "damage {r:?} escapes the view box 0,0 100x50"
            );
        }
    }

    /// A structural change in the child (the diff cannot pair items) still
    /// falls back to the whole view. Precision is an optimisation; correctness
    /// is not negotiable.
    #[test]
    fn a_structural_child_change_still_damages_the_whole_view() {
        let unscrolled = ScrollOffsetMap::default();
        let dom = DomId { inner: 1 };
        let parent = dlist(vec![DisplayListItem::VirtualView {
            child_dom_id: dom,
            bounds: wlr(5.0, 6.0, 40.0, 30.0),
            clip_rect: wlr(5.0, 6.0, 40.0, 30.0),
            content_offset: Default::default(),
        }]);
        // Present last frame, gone this frame: nothing to diff against.
        let only = Arc::new(dlist(vec![opaque_rect(0.0, 0.0, 10.0, 10.0)]));
        let mut cur: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        let prev: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        cur.insert(dom, Arc::clone(&only));

        let d = compute_virtual_view_damage(&parent, &cur, &prev, &unscrolled);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].size.width, 40.0);
        assert_eq!(d[0].size.height, 30.0);
    }

    /// A view inside a scrolled frame is PAINTED at its box minus the frame's
    /// offset (the rasteriser draws at `pos - accumulated_scroll`), so that is
    /// where a change inside it must be damaged. Damaged at its content
    /// position, the repaint lands a scroll offset below the view: the Video
    /// card of AzWidgets, far down a scrolled page, froze on its first frame.
    #[test]
    fn a_virtual_view_inside_a_scrolled_frame_is_damaged_where_it_is_painted() {
        let scrolled_view = DomId { inner: 1 };
        let unscrolled_view = DomId { inner: 2 };
        // Frame 7 clips 0,0 200x100; the first view sits at content y 300 in
        // it. The second view comes after the frame, which does not move it.
        let parent = dlist(vec![
            push_scroll(7, 0.0, 0.0, 200.0, 100.0),
            DisplayListItem::VirtualView {
                child_dom_id: scrolled_view,
                bounds: wlr(10.0, 300.0, 180.0, 60.0),
                clip_rect: wlr(10.0, 300.0, 180.0, 60.0),
                content_offset: Default::default(),
            },
            DisplayListItem::PopScrollFrame,
            DisplayListItem::VirtualView {
                child_dom_id: unscrolled_view,
                bounds: wlr(10.0, 120.0, 50.0, 20.0),
                clip_rect: wlr(10.0, 120.0, 50.0, 20.0),
                content_offset: Default::default(),
            },
        ]);
        let before = Arc::new(dlist(vec![opaque_rect(0.0, 0.0, 180.0, 60.0)]));
        let after = Arc::new(dlist(vec![rect_item(
            0.0,
            0.0,
            180.0,
            60.0,
            ColorU {
                r: 30,
                g: 220,
                b: 30,
                a: 255,
            },
        )]));
        let mut prev: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        let mut cur: BTreeMap<DomId, Arc<DisplayList>> = BTreeMap::new();
        for dom in [scrolled_view, unscrolled_view] {
            prev.insert(dom, Arc::clone(&before));
            cur.insert(dom, Arc::clone(&after));
        }
        let mut scrolled = ScrollOffsetMap::new();
        scrolled.insert(7, (0.0, 300.0));

        let d = compute_virtual_view_damage(&parent, &cur, &prev, &scrolled);

        let covers = |x: f32, y: f32| {
            d.iter().any(|r| {
                x >= r.origin.x
                    && x < r.origin.x + r.size.width
                    && y >= r.origin.y
                    && y < r.origin.y + r.size.height
            })
        };
        assert!(
            covers(50.0, 30.0),
            "the scrolled view is painted at y 0..60, so its change is damaged there, got {d:?}"
        );
        assert!(
            !d.iter().any(|r| r.origin.y >= 300.0),
            "nothing is damaged at the view's content position (y 300), got {d:?}"
        );
        assert!(
            covers(20.0, 125.0),
            "a view after the frame keeps its own position, got {d:?}"
        );
    }

    // ---- what changed inside a view is damaged where the view's pixels are painted ----
    //
    // `compute_virtual_view_damage` found the damage in the child's own 0-relative space, and
    // each way a view can be placed was a hole in the move to the screen: the first version
    // knew no scrolling at all (a caret blinking in an unscrolled document), the second the scroll
    // frames around the view; the content offset - the view's own scroll, `window origin -
    // scroll offset` - had the wrong sign, and the frames inside and around the view (a
    // zoomed map's frame, a sliding card) were read at the matrices they were built with.

    const RED: ColorU = ColorU { r: 255, g: 0, b: 0, a: 255 };
    const GREEN: ColorU = ColorU { r: 0, g: 255, b: 0, a: 255 };

    /// Whether some rect of `d` is `(x, y, w, h)`.
    fn has_rect(d: &[LogicalRect], (x, y, w, h): (f32, f32, f32, f32)) -> bool {
        d.iter().any(|r| {
            (r.origin.x - x).abs() < 0.01
                && (r.origin.y - y).abs() < 0.01
                && (r.size.width - w).abs() < 0.01
                && (r.size.height - h).abs() < 0.01
        })
    }

    /// The two frames of a view: its child `child` before and after.
    fn child_pair(
        before: DisplayList,
        after: DisplayList,
    ) -> (BTreeMap<DomId, Arc<DisplayList>>, BTreeMap<DomId, Arc<DisplayList>>) {
        (views_of(vec![(1, after)]), views_of(vec![(1, before)]))
    }

    /// The content of a view is painted at the box's corner PLUS the item's content offset
    /// (`raster.rs`, the `VirtualView` arm): a view scrolled to the right by 30 px and down
    /// by 5 carries (-30, -5), and what is at (100, 50) in its content is at (110 - 30,
    /// 70 - 5) on screen. The damage of a change in it is there too - with the offset's sign
    /// the other way it landed `2 x offset` from the pixels that changed, repainted a
    /// neighbour's and left the old pixels standing.
    #[test]
    fn a_change_inside_a_scrolled_view_is_damaged_where_its_content_is_painted() {
        let before = dlist(vec![opaque_rect(0.0, 0.0, 400.0, 300.0), rect_item(100.0, 50.0, 20.0, 10.0, RED)]);
        let after = dlist(vec![opaque_rect(0.0, 0.0, 400.0, 300.0), rect_item(100.0, 50.0, 20.0, 10.0, GREEN)]);
        let (cur, prev) = child_pair(before, after);

        // The view's box is (10, 20) 200 x 100, scrolled by (30, 5).
        let parent = dlist(vec![view_item(1, 10.0, 20.0, 200.0, 100.0, (-30.0, -5.0))]);
        let d = compute_virtual_view_damage(&parent, &cur, &prev, &ScrollOffsetMap::new());
        assert!(
            has_rect(&d, (80.0, 65.0, 20.0, 10.0)),
            "(100, 50) of the content is at (10 - 30 + 100, 20 - 5 + 50): {d:?}"
        );

        // A view whose window starts past the scroll offset (the materialized rows begin at 100,
        // the scroll is at 40) carries a POSITIVE offset: its content is further right.
        let parent = dlist(vec![view_item(1, 10.0, 20.0, 200.0, 100.0, (15.0, 4.0))]);
        let d = compute_virtual_view_damage(&parent, &cur, &prev, &ScrollOffsetMap::new());
        assert!(
            has_rect(&d, (125.0, 74.0, 20.0, 10.0)),
            "(10 + 15 + 100, 20 + 4 + 50): {d:?}"
        );
    }

    /// A change the view's scroll put outside its box is behind the view's clip: those pixels
    /// are a neighbour's, not the view's, and are not damaged.
    #[test]
    fn a_change_scrolled_out_of_a_view_is_not_damaged() {
        let before = dlist(vec![opaque_rect(0.0, 0.0, 400.0, 300.0), rect_item(100.0, 50.0, 20.0, 10.0, RED)]);
        let after = dlist(vec![opaque_rect(0.0, 0.0, 400.0, 300.0), rect_item(100.0, 50.0, 20.0, 10.0, GREEN)]);
        let (cur, prev) = child_pair(before, after);
        let parent = dlist(vec![view_item(1, 10.0, 20.0, 200.0, 100.0, (-150.0, 0.0))]);
        let d = compute_virtual_view_damage(&parent, &cur, &prev, &ScrollOffsetMap::new());
        // (100, 50) is at x = 10 - 150 + 100 = -40, left of the box: nothing of it is shown.
        assert!(d.is_empty(), "the change is left of the view's box: {d:?}");
    }

    /// A view inside a frame that scales what it paints is painted through the frame's LIVE
    /// matrix (the list holds the matrix it was built with): a tile that arrives in a map
    /// shown through a zoomed frame is damaged where the zoom paints it.
    #[test]
    fn a_change_inside_a_view_inside_a_scaled_frame_is_damaged_through_the_live_matrix() {
        let before = dlist(vec![rect_item(10.0, 10.0, 20.0, 10.0, RED)]);
        let after = dlist(vec![rect_item(10.0, 10.0, 20.0, 10.0, GREEN)]);
        let (cur, prev) = child_pair(before, after);
        let parent = dlist(frame_around(9, (0.0, 0.0, 400.0, 300.0), view_item(1, 50.0, 40.0, 100.0, 60.0, (0.0, 0.0))));

        let live: HashMap<usize, ComputedTransform3D> = [(9, scale(2.0))].into_iter().collect();
        let values = FrameValues { old: Some(&live), new: Some(&live), ..FrameValues::default() };
        let d = compute_virtual_view_damage_live(
            &parent,
            &cur,
            &prev,
            &ScrollOffsetMap::new(),
            &ScrollOffsetMap::new(),
            values,
        );
        // (10, 10) of the child is (60, 50) in the window's list, and twice that - (120, 100) - on
        // screen; 20 x 10 is 40 x 20. Through a composited (scaled) frame the rect grows by what
        // the resampling paints past the image (A1-64, `FrameStack::map`): 2 px in the frame's
        // space, x 2 by its scale, + 1 px where it lands = 5 px a side:
        // (120 - 5, 100 - 5) 40 + 10 x 20 + 10. (The test asked the bare image, 40 x 20 @ (120, 100).)
        assert!(has_rect(&d, (115.0, 95.0, 50.0, 30.0)), "{d:?}");
    }

    /// A change under a frame INSIDE the view: the frame is painted with its live matrix as
    /// the view's own list is, so the damage is where the frame paints the change in the frame
    /// before and in this one.
    #[test]
    fn a_change_under_a_live_matrix_inside_a_view_is_damaged_where_the_frame_paints_it() {
        let inner = |color| dlist(frame_around(3, (0.0, 0.0, 100.0, 100.0), rect_item(10.0, 10.0, 20.0, 10.0, color)));
        let (cur, prev) = child_pair(inner(RED), inner(GREEN));
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 300.0, 200.0, (0.0, 0.0))]);

        // The frame is moved by (20, 10) in both frames.
        let live: HashMap<usize, ComputedTransform3D> = [(3, translate(20.0, 10.0))].into_iter().collect();
        let d = compute_virtual_view_damage_live(
            &parent,
            &cur,
            &prev,
            &ScrollOffsetMap::new(),
            &ScrollOffsetMap::new(),
            FrameValues { old: Some(&live), new: Some(&live), ..FrameValues::default() },
        );
        // (10, 10) of the frame is at (30, 20) of the child and at (80, 60) on screen.
        assert!(has_rect(&d, (80.0, 60.0, 20.0, 10.0)), "{d:?}");
    }

    /// A scroll box INSIDE the view, scrolled: its items are in the box's content and painted
    /// at the content minus the offset - in the view's own space, before the view puts it
    /// on screen.
    #[test]
    fn a_change_inside_a_scroll_box_of_a_view_is_damaged_where_the_box_paints_it() {
        let boxed = |color| {
            dlist(vec![
                push_scroll(77, 0.0, 0.0, 100.0, 60.0),
                rect_item(0.0, 100.0, 50.0, 10.0, color),
                DisplayListItem::PopScrollFrame,
            ])
        };
        let (cur, prev) = child_pair(boxed(RED), boxed(GREEN));
        let parent = dlist(vec![view_item(1, 10.0, 20.0, 200.0, 100.0, (0.0, 0.0))]);
        let mut offsets = ScrollOffsetMap::new();
        offsets.insert(77, (0.0, 80.0));
        let d = compute_virtual_view_damage_live(
            &parent,
            &cur,
            &prev,
            &offsets,
            &offsets,
            FrameValues::default(),
        );
        // Content y 100 less the offset 80: 20 inside the box, at the view's corner.
        assert!(has_rect(&d, (10.0, 40.0, 50.0, 10.0)), "{d:?}");
    }

    /// A view inside a view re-renders in place on its own - the page's list does not change
    /// and neither does the list of the view that holds it: the change is damaged through
    /// both boxes.
    #[test]
    fn a_view_inside_a_view_that_renders_in_place_is_damaged_through_both_boxes() {
        let parent = dlist(vec![view_item(1, 50.0, 40.0, 300.0, 200.0, (0.0, 0.0))]);
        // The middle list is the same list in both frames: only the inner view's content moved.
        let middle = Arc::new(dlist(vec![view_item(2, 20.0, 10.0, 200.0, 100.0, (-4.0, -6.0))]));
        let before = Arc::new(dlist(vec![rect_item(30.0, 40.0, 10.0, 10.0, RED)]));
        let after = Arc::new(dlist(vec![rect_item(30.0, 40.0, 10.0, 10.0, GREEN)]));
        let prev: BTreeMap<DomId, Arc<DisplayList>> =
            [(DomId { inner: 1 }, Arc::clone(&middle)), (DomId { inner: 2 }, before)].into_iter().collect();
        let cur: BTreeMap<DomId, Arc<DisplayList>> =
            [(DomId { inner: 1 }, middle), (DomId { inner: 2 }, after)].into_iter().collect();

        let d = compute_virtual_view_damage(&parent, &cur, &prev, &ScrollOffsetMap::new());
        // (30, 40) of the inner view is at (20 - 4 + 30, 10 - 6 + 40) = (46, 44) of the middle
        // one and at (50 + 46, 40 + 44) = (96, 84) of the window.
        assert!(has_rect(&d, (96.0, 84.0, 10.0, 10.0)), "{d:?}");
    }

    // ============================== apply_layer_filters ======================

    #[test]
    fn filters_empty_list_is_a_noop() {
        let mut p = solid(2, 2, [10, 20, 30, 40]);
        apply_layer_filters(&mut p, &[], 1.0);
        assert_eq!(at(&p, 0, 0), [10, 20, 30, 40]);
    }

    #[test]
    fn filter_opacity_saturates_at_both_ends() {
        let mut zero = solid(2, 2, [10, 20, 30, 255]);
        apply_layer_filters(
            &mut zero,
            &[StyleFilter::Opacity(PercentageValue::new(0.0))],
            1.0,
        );
        assert_eq!(at(&zero, 0, 0)[3], 0, "0% → fully transparent");

        let mut half = solid(2, 2, [10, 20, 30, 255]);
        apply_layer_filters(
            &mut half,
            &[StyleFilter::Opacity(PercentageValue::new(50.0))],
            1.0,
        );
        assert_eq!(at(&half, 0, 0)[3], 127, "50% → 127 (127.5 truncated)");

        let mut over = solid(2, 2, [10, 20, 30, 255]);
        apply_layer_filters(
            &mut over,
            &[StyleFilter::Opacity(PercentageValue::new(500.0))],
            1.0,
        );
        assert_eq!(at(&over, 0, 0)[3], 255, "500% must clamp, not wrap");

        let mut neg = solid(2, 2, [10, 20, 30, 255]);
        apply_layer_filters(
            &mut neg,
            &[StyleFilter::Opacity(PercentageValue::new(-100.0))],
            1.0,
        );
        assert_eq!(
            at(&neg, 0, 0)[3],
            0,
            "a negative percentage clamps to 0, not to 255"
        );
        assert_eq!(at(&neg, 0, 0)[0], 10, "RGB is untouched by opacity");
    }

    #[test]
    fn filter_nan_percentage_quantizes_to_zero_and_does_not_panic() {
        // PercentageValue is fixed-point (isize ×1000): `NaN as isize` saturates
        // to 0, so a NaN filter amount degrades to 0% rather than poisoning the
        // pixels with NaN.
        let mut p = solid(2, 2, [200, 100, 50, 255]);
        apply_layer_filters(
            &mut p,
            &[StyleFilter::Grayscale(PercentageValue::new(f32::NAN))],
            1.0,
        );
        assert_eq!(
            at(&p, 0, 0),
            [200, 100, 50, 255],
            "NaN amount ⇒ 0% ⇒ identity"
        );
    }

    #[test]
    fn filter_brightness_clamps_below_zero_and_above_white() {
        let mut dark = solid(2, 2, [200, 100, 50, 255]);
        apply_layer_filters(
            &mut dark,
            &[StyleFilter::Brightness(PercentageValue::new(-500.0))],
            1.0,
        );
        assert_eq!(
            at(&dark, 0, 0),
            [0, 0, 0, 255],
            "negative brightness floors at black"
        );

        let mut bright = solid(2, 2, [100, 100, 100, 255]);
        apply_layer_filters(
            &mut bright,
            &[StyleFilter::Brightness(PercentageValue::new(100_000.0))],
            1.0,
        );
        assert_eq!(
            at(&bright, 0, 0),
            [255, 255, 255, 255],
            "huge brightness saturates to white"
        );
    }

    #[test]
    fn filter_grayscale_and_saturate_agree_at_their_extremes() {
        // luma(255, 0, 0) = 0.2126 * 255 ≈ 54
        let mut gray = solid(2, 2, [255, 0, 0, 255]);
        apply_layer_filters(
            &mut gray,
            &[StyleFilter::Grayscale(PercentageValue::new(100.0))],
            1.0,
        );
        let g = at(&gray, 0, 0);
        assert_eq!(
            (g[0], g[1], g[2]),
            (54, 54, 54),
            "full grayscale → luma on every channel"
        );
        assert_eq!(g[3], 255, "alpha untouched");

        let mut desat = solid(2, 2, [255, 0, 0, 255]);
        apply_layer_filters(
            &mut desat,
            &[StyleFilter::Saturate(PercentageValue::new(0.0))],
            1.0,
        );
        assert_eq!(at(&desat, 0, 0), g, "saturate(0) == grayscale(1)");
    }

    #[test]
    fn filter_grayscale_amount_over_100_percent_is_clamped() {
        let mut a = solid(2, 2, [255, 0, 0, 255]);
        apply_layer_filters(
            &mut a,
            &[StyleFilter::Grayscale(PercentageValue::new(100.0))],
            1.0,
        );
        let mut b = solid(2, 2, [255, 0, 0, 255]);
        apply_layer_filters(
            &mut b,
            &[StyleFilter::Grayscale(PercentageValue::new(9999.0))],
            1.0,
        );
        assert_eq!(
            at(&a, 0, 0),
            at(&b, 0, 0),
            "amount is clamped to 1.0 — no overshoot"
        );
    }

    #[test]
    fn filter_invert_full_inverts_rgb_only() {
        let mut p = solid(2, 2, [0, 0, 255, 200]);
        apply_layer_filters(
            &mut p,
            &[StyleFilter::Invert(PercentageValue::new(100.0))],
            1.0,
        );
        assert_eq!(at(&p, 0, 0), [255, 255, 0, 200]);
    }

    #[test]
    fn filter_hue_rotate_by_zero_preserves_the_colour() {
        let mut p = solid(2, 2, [200, 100, 50, 255]);
        apply_layer_filters(&mut p, &[StyleFilter::HueRotate(AngleValue::deg(0.0))], 1.0);
        let g = at(&p, 0, 0);
        for (got, want) in g.iter().zip([200u8, 100, 50, 255].iter()) {
            assert!(
                (i32::from(*got) - i32::from(*want)).abs() <= 2,
                "identity hue rotation must round-trip (±2 for f32 matrix error), got {g:?}"
            );
        }
    }

    #[test]
    fn filter_blur_with_no_effective_radius_is_a_noop() {
        let base = solid(8, 8, [10, 20, 30, 255]);
        let blur = |px: f32| {
            StyleFilter::Blur(StyleBlur {
                width: PixelValue::px(px),
                height: PixelValue::px(px),
            })
        };

        let mut zero = solid(8, 8, [10, 20, 30, 255]);
        apply_layer_filters(&mut zero, &[blur(0.0)], 1.0);
        assert_eq!(zero.data(), base.data(), "0px radius → skipped");

        let mut neg = solid(8, 8, [10, 20, 30, 255]);
        apply_layer_filters(&mut neg, &[blur(-8.0)], 1.0);
        assert_eq!(
            neg.data(),
            base.data(),
            "a negative radius casts to 0, it must not wrap"
        );

        let mut nan_dpi = solid(8, 8, [10, 20, 30, 255]);
        apply_layer_filters(&mut nan_dpi, &[blur(4.0)], f32::NAN);
        assert_eq!(nan_dpi.data(), base.data(), "NaN dpi → radius 0 → skipped");

        let mut zero_dpi = solid(8, 8, [10, 20, 30, 255]);
        apply_layer_filters(&mut zero_dpi, &[blur(4.0)], 0.0);
        assert_eq!(zero_dpi.data(), base.data(), "dpi 0 → radius 0 → skipped");
    }

    #[test]
    fn filter_blur_softens_a_hard_edge() {
        let mut p = AzulPixmap::new(16, 16).unwrap();
        p.fill(0, 0, 0, 255);
        p.fill_rect(8, 0, 8, 16, 255, 255, 255, 255); // right half white
        let before = p.data().to_vec();
        apply_layer_filters(
            &mut p,
            &[StyleFilter::Blur(StyleBlur {
                width: PixelValue::px(2.0),
                height: PixelValue::px(2.0),
            })],
            1.0,
        );
        assert_ne!(
            p.data(),
            &before[..],
            "a 2px blur must actually change pixels"
        );
        assert_eq!(
            p.data().len(),
            before.len(),
            "the buffer must not be reallocated"
        );
    }

    #[test]
    fn filter_unimplemented_variants_are_noops() {
        let mut p = solid(2, 2, [10, 20, 30, 255]);
        apply_layer_filters(&mut p, &[StyleFilter::ComponentTransfer], 1.0);
        assert_eq!(at(&p, 0, 0), [10, 20, 30, 255]);
    }

    #[test]
    fn filter_chain_applies_in_order() {
        let mut p = solid(2, 2, [255, 0, 0, 255]);
        apply_layer_filters(
            &mut p,
            &[
                StyleFilter::Brightness(PercentageValue::new(0.0)), // → black
                StyleFilter::Invert(PercentageValue::new(100.0)),   // → white
            ],
            1.0,
        );
        assert_eq!(
            at(&p, 0, 0),
            [255, 255, 255, 255],
            "filters must compose left-to-right"
        );
    }

    const FLOOD: ColorU = ColorU {
        r: 200,
        g: 100,
        b: 50,
        a: 255,
    };

    /// `flood(c)` REPLACES every pixel with `c` (WebRender's semantics) -
    /// which is exactly why a tint needs a composite step after it (E15).
    #[test]
    fn filter_flood_replaces_every_pixel() {
        let mut p = solid(2, 2, [10, 20, 30, 0]);
        apply_layer_filters(&mut p, &[StyleFilter::Flood(FLOOD)], 1.0);
        assert_eq!(at(&p, 0, 0), [200, 100, 50, 255]);
        assert_eq!(at(&p, 1, 1), [200, 100, 50, 255]);
    }

    /// `flood(c) composite(in)`: the flood, kept only where the SOURCE - the
    /// layer as it was before the filter chain - has alpha.
    #[test]
    fn filter_flood_composite_in_keeps_the_flood_inside_the_source_alpha() {
        use azul_css::props::style::filter::StyleCompositeFilter;

        let mut p = solid(3, 1, [0, 0, 0, 0]);
        p.data_mut()[0..4].copy_from_slice(&[0, 0, 0, 255]); // opaque ink
        p.data_mut()[4..8].copy_from_slice(&[0, 0, 0, 128]); // half-covered edge
        apply_layer_filters(
            &mut p,
            &[
                StyleFilter::Flood(FLOOD),
                StyleFilter::Composite(StyleCompositeFilter::In),
            ],
            1.0,
        );
        assert_eq!(at(&p, 0, 0), [200, 100, 50, 255], "the ink takes the flood");
        let edge = at(&p, 1, 0);
        assert_eq!(&edge[..3], &[200, 100, 50], "an edge keeps the flood's colour");
        assert!(
            (i32::from(edge[3]) - 128).abs() <= 1,
            "...at the source's coverage, got {edge:?}"
        );
        assert_eq!(at(&p, 2, 0)[3], 0, "the transparent margin stays transparent");
    }

    #[test]
    fn filter_composite_out_keeps_the_flood_outside_the_source_alpha() {
        use azul_css::props::style::filter::StyleCompositeFilter;

        let mut p = solid(2, 1, [0, 0, 0, 0]);
        p.data_mut()[0..4].copy_from_slice(&[0, 0, 0, 255]);
        apply_layer_filters(
            &mut p,
            &[
                StyleFilter::Flood(FLOOD),
                StyleFilter::Composite(StyleCompositeFilter::Out),
            ],
            1.0,
        );
        assert_eq!(at(&p, 0, 0)[3], 0);
        assert_eq!(at(&p, 1, 0), [200, 100, 50, 255]);
    }

    // ============================== allocate_layers_from_display_list ========

    #[test]
    fn allocate_layers_on_empty_display_list_keeps_only_the_root() {
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(&dlist(vec![]), 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c.layers.len(), 1);
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(root.display_list_range, (0, 0));
        assert!(root.children.is_empty());
    }

    /// A display list that wants one layer of every kind.
    /// One group of each promotable kind, side by side: none paints over
    /// another, so each keeps its layer (a group the list paints over later
    /// is painted in place - `painted_over_later`).
    fn layer_soup() -> DisplayList {
        dlist(vec![
            push_scroll(1, 0.0, 0.0, 20.0, 20.0),
            rect_item(
                0.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                },
            ),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PushOpacity {
                bounds: wlr(22.0, 0.0, 20.0, 20.0),
                opacity: 0.5,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(
                22.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                },
            ),
            DisplayListItem::PopOpacity,
            DisplayListItem::PushFilter {
                bounds: wlr(44.0, 0.0, 20.0, 20.0),
                filters: vec![StyleFilter::Blur(StyleBlur {
                    width: PixelValue::px(2.0),
                    height: PixelValue::px(2.0),
                })],
            },
            rect_item(
                44.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                },
            ),
            DisplayListItem::PopFilter,
        ])
    }

    #[test]
    fn allocate_layers_skips_an_empty_scroll_frame() {
        // THE first-draw placeholder-strip bug: an EMPTY scroll frame (every
        // empty TextInput's value <p>) allocated a layer whose pixbuf was
        // never seeded, cleared or rendered - but still composited its
        // never-initialized OPAQUE WHITE pixels over the parent, erasing
        // the sibling placeholder text under it on the first (fully
        // layered) frame. Empty groups must allocate NOTHING, and the pop
        // must not disturb the stack pairing of surrounding frames.
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 40.0, 40.0),
            rect_item(
                0.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                },
            ),
            push_scroll(2, 2.0, 2.0, 10.0, 10.0),
            DisplayListItem::PopScrollFrame,
            rect_item(
                0.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                },
            ),
            DisplayListItem::PopScrollFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(
            c.layers.len(),
            2,
            "root + outer only; the empty inner frame allocates nothing"
        );
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(root.children.len(), 1);
        let outer = c.layers.get(&root.children[0]).unwrap();
        assert_eq!(outer.scroll_id, Some(1));
        assert!(
            outer.children.is_empty(),
            "the empty inner frame must not appear as a child"
        );
        assert_eq!(
            outer.display_list_range,
            (1, 5),
            "outer range runs to ITS OWN pop, not the inner one"
        );
    }

    #[test]
    fn allocate_layers_at_dpi_one_creates_one_layer_per_group() {
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(&layer_soup(), 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c.layers.len(), 4, "root + scroll + opacity + blur");
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(
            root.children.len(),
            3,
            "all three are direct children of the root"
        );
    }

    #[test]
    fn a_group_the_list_paints_over_later_is_painted_in_place() {
        // A layer is composited after ALL of its parent's own items, so a
        // group something later overlaps keeps list order only in place.
        let blue = ColorU {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 20.0, 20.0),
            rect_item(0.0, 0.0, 16.0, 16.0, blue),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PushOpacity {
                bounds: wlr(30.0, 0.0, 20.0, 20.0),
                opacity: 0.5,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(30.0, 0.0, 16.0, 16.0, blue),
            DisplayListItem::PopOpacity,
            // Over both groups, painted after them.
            rect_item(10.0, 5.0, 30.0, 5.0, blue),
        ]);
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(
            c.layers.len(),
            1,
            "the scroll frame and the translucent group are painted over later: both in place"
        );

        // The same groups with the later rect beside them keep their layers.
        let mut beside = list.clone();
        beside.items[6] = rect_item(0.0, 40.0, 30.0, 5.0, blue);
        let mut c2 = CompositorState::new(64, 64);
        c2.allocate_layers_from_display_list(&beside, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c2.layers.len(), 3, "root + scroll + opacity");
    }

    #[test]
    fn a_rect_painted_over_a_scroll_frame_later_is_on_top_of_it() {
        let (red, blue) = (
            ColorU {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
            ColorU {
                r: 0,
                g: 0,
                b: 255,
                a: 255,
            },
        );
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 40.0, 40.0),
            rect_item(0.0, 0.0, 40.0, 40.0, red),
            DisplayListItem::PopScrollFrame,
            rect_item(10.0, 10.0, 10.0, 10.0, blue),
        ]);
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(64, 64).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(at(&out, 15, 15), [0, 0, 255, 255], "the later rect is on top");
        assert_eq!(at(&out, 30, 30), [255, 0, 0, 255], "the frame's content around it");
    }

    #[test]
    fn allocate_layers_at_degenerate_dpi_creates_no_layers() {
        for dpi in [0.0_f32, -2.0, f32::NAN] {
            let mut c = CompositorState::new(64, 64);
            c.allocate_layers_from_display_list(
                &layer_soup(),
                dpi,
                &HashMap::new(),
                &HashMap::new(),
            );
            assert_eq!(
                c.layers.len(),
                1,
                "dpi {dpi} yields a 0-pixel pixbuf — the layer must be skipped, not allocated"
            );
        }
    }

    #[test]
    fn allocate_layers_zero_sized_scroll_frame_is_skipped() {
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 0.0, 0.0),
            DisplayListItem::PopScrollFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c.layers.len(), 1, "a 0×0 clip cannot get a pixbuf");
    }

    #[test]
    fn allocate_layers_scroll_frame_records_id_and_range() {
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            push_scroll(7, 5.0, 6.0, 20.0, 20.0),
            opaque_rect(0.0, 0.0, 10.0, 10.0),
            DisplayListItem::PopScrollFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c.layers.len(), 2);
        let l = c
            .layers
            .values()
            .find(|l| l.scroll_id == Some(7))
            .expect("scroll layer");
        assert_eq!(
            l.display_list_range,
            (1, 2),
            "range is (push+1, matching pop)"
        );
        assert_eq!(l.bounds.origin.x, 5.0);
        assert_eq!((l.pixbuf.width(), l.pixbuf.height()), (20, 20));
    }

    #[test]
    fn allocate_layers_unbalanced_pops_do_not_underflow_the_stack() {
        // The doc claims this panics on stack underflow — it must not.
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopOpacity,
            DisplayListItem::PopFilter,
            DisplayListItem::PopReferenceFrame,
            DisplayListItem::PopBackdropFilter,
            DisplayListItem::PopScrollFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(
            c.layers.len(),
            1,
            "stray pops are ignored, the root survives"
        );
    }

    #[test]
    fn allocate_layers_unmatched_push_runs_to_the_end_of_the_list() {
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 20.0, 20.0),
            opaque_rect(0.0, 0.0, 5.0, 5.0),
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let l = c.layers.values().find(|l| l.scroll_id == Some(1)).unwrap();
        assert_eq!(
            l.display_list_range,
            (1, 2),
            "an unmatched push clamps to items.len()"
        );
    }

    #[test]
    fn allocate_layers_opacity_edge_values() {
        // opacity >= 1.0 and NaN must NOT allocate a layer (`*opacity < 1.0`).
        for op in [1.0_f32, 2.0, f32::NAN] {
            let mut c = CompositorState::new(64, 64);
            let list = dlist(vec![
                DisplayListItem::PushOpacity {
                    bounds: wlr(0.0, 0.0, 20.0, 20.0),
                    opacity: op,
                    opacity_key: None,
                    mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
                },
                DisplayListItem::PopOpacity,
            ]);
            c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
            assert_eq!(c.layers.len(), 1, "opacity {op} needs no layer");
        }
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            DisplayListItem::PushOpacity {
                bounds: wlr(0.0, 0.0, 20.0, 20.0),
                opacity: -3.0,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(
                0.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                },
            ),
            DisplayListItem::PopOpacity,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(
            c.layers.len(),
            2,
            "a negative opacity still needs its own layer"
        );
    }

    #[test]
    fn allocate_layers_identity_reference_frame_is_not_promoted() {
        let mut c = CompositorState::new(64, 64);
        let ident = dlist(vec![ref_frame(1), DisplayListItem::PopReferenceFrame]);
        c.allocate_layers_from_display_list(&ident, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c.layers.len(), 1, "an identity transform needs no layer");

        let framed = |m: ComputedTransform3D| {
            dlist(vec![
                DisplayListItem::PushReferenceFrame {
                    transform_key: TransformKey { id: 1 },
                    initial_transform: m,
                    bounds: wlr(0.0, 0.0, 20.0, 20.0),
                },
                rect_item(
                    0.0,
                    0.0,
                    16.0,
                    16.0,
                    ColorU {
                        r: 0,
                        g: 0,
                        b: 255,
                        a: 255,
                    },
                ),
                DisplayListItem::PopReferenceFrame,
            ])
        };
        // A translation is painted in place, moved, as the rasteriser paints
        // it: a layer of its own would blend its content twice.
        let mut c2 = CompositorState::new(64, 64);
        c2.allocate_layers_from_display_list(
            &framed(translate(20.0, 10.0)),
            1.0,
            &HashMap::new(),
            &HashMap::new(),
        );
        assert_eq!(c2.layers.len(), 1, "a translated frame needs no layer");

        let mut c3 = CompositorState::new(64, 64);
        c3.allocate_layers_from_display_list(
            &framed(scale(2.0)),
            1.0,
            &HashMap::new(),
            &HashMap::new(),
        );
        assert_eq!(c3.layers.len(), 2, "a scaled frame gets its own layer");
        let l = c3.layers.values().find(|l| l.id != c3.root_layer).unwrap();
        assert!(!l.transform.is_identity(IDENTITY_EPSILON_F64));
    }

    /// A layer opened inside a translated frame is moved with it: the frame
    /// is painted in place, so the layer inherits its translation as it
    /// inherits the offset of a scroll frame painted in place.
    #[test]
    fn a_layer_inside_a_translated_frame_is_moved_with_it() {
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let mut live: HashMap<usize, ComputedTransform3D> = HashMap::new();
        live.insert(1, translate(8.0, 4.0));
        let list = dlist(vec![
            DisplayListItem::PushReferenceFrame {
                transform_key: TransformKey { id: 1 },
                initial_transform: ComputedTransform3D::IDENTITY,
                bounds: wlr(0.0, 0.0, 8.0, 8.0),
            },
            DisplayListItem::PushOpacity {
                bounds: wlr(0.0, 0.0, 8.0, 8.0),
                opacity: 0.5,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(0.0, 0.0, 8.0, 8.0, red),
            DisplayListItem::PopOpacity,
            DisplayListItem::PopReferenceFrame,
        ]);
        let mut c = CompositorState::new(24, 24);
        c.allocate_layers_from_display_list(&list, 1.0, &live, &HashMap::new());
        assert_eq!(c.layers.len(), 2, "only the opacity group is a layer");
        let (rr, mut gc, _) = render_deps();
        let st = CpuRenderState {
            transforms: live,
            ..CpuRenderState::new(ScrollOffsetMap::new())
        };
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(24, 24).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(at(&out, 2, 2), [255, 255, 255, 255], "nothing at the layout place");
        let moved = at(&out, 12, 8);
        assert!(
            moved[0] == 255 && (120..136).contains(&moved[1]),
            "the faded box is moved by (8, 4): {moved:?}"
        );
    }

    /// A2-cpu-06 (the layered clip): a layer under a clip that ends between device pixels is
    /// cut to the pixels a paint under the clip may write (`AzRect::pixel_box`: both edges
    /// truncated). A clip (4.5, 0) 10 x 8 at a scale factor of 1 is 4.5 .. 14.5: a fill under
    /// it writes the columns 4 .. 13, and so does the opacity group's layer.
    /// Mutation: `round()` on the clip's edges (5 .. 15) leaves column 4 white and paints 14.
    #[test]
    fn a_layer_is_cut_by_the_clip_around_it_where_a_fill_is_cut() {
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let list = dlist(vec![
            DisplayListItem::PushClip {
                bounds: wlr(4.5, 0.0, 10.0, 8.0),
                border_radius: crate::solver3::display_list::BorderRadius::default(),
            },
            DisplayListItem::PushOpacity {
                bounds: wlr(0.0, 0.0, 24.0, 8.0),
                opacity: 0.5,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(0.0, 0.0, 24.0, 8.0, red),
            DisplayListItem::PopOpacity,
            DisplayListItem::PopClip,
        ]);
        let mut c = CompositorState::new(24, 24);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c.layers.len(), 2, "premise: the opacity group is a layer");
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(24, 24).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        let white = [255, 255, 255, 255];
        assert_eq!(at(&out, 3, 4), white, "left of the clip");
        assert_ne!(at(&out, 4, 4), white, "the column the clip starts in is the clip's");
        assert_ne!(at(&out, 13, 4), white, "its last whole column");
        assert_eq!(at(&out, 14, 4), white, "the column it ends in is not written, as for a fill");
    }

    /// The matrix baked into a `PushReferenceFrame` is the value at display-list
    /// BUILD time. An animated transform changes every frame without the list
    /// being rebuilt, so layer allocation must read the LIVE value.
    ///
    /// This is the failure that made engine-driven transitions invisible: the
    /// FLIP seeds a node at identity on the frame the DOM changes, so the baked
    /// matrix is identity, so no layer was promoted — and every later sample
    /// landed in a `transform_stack` that `render_single_item` never reads,
    /// because transforms are realised by layers, not by the item walk. The node
    /// jumped from its old rect to its new one with nothing in between.
    #[test]
    fn allocate_layers_reference_frame_reads_the_live_transform_not_the_baked_one() {
        let mut live: HashMap<usize, ComputedTransform3D> = HashMap::new();
        live.insert(1, scale(3.0));

        // Baked identity, live scaled: the node IS resampled this frame.
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(
            &dlist(vec![
                ref_frame(1),
                rect_item(
                    0.0,
                    0.0,
                    16.0,
                    16.0,
                    ColorU {
                        r: 0,
                        g: 0,
                        b: 255,
                        a: 255,
                    },
                ),
                DisplayListItem::PopReferenceFrame,
            ]),
            1.0,
            &live,
            &HashMap::new(),
        );
        assert_eq!(
            c.layers.len(),
            2,
            "a live-animated frame must be promoted to a layer"
        );
        let l = c.layers.values().find(|l| l.id != c.root_layer).unwrap();
        assert!(
            (l.transform.sx - 3.0).abs() < 0.001,
            "layer must carry the LIVE matrix, got sx={}",
            l.transform.sx
        );
    }

    /// The reverse direction, and the one that leaves visible damage: a settled
    /// animation publishes identity, and if allocation still trusted the baked
    /// matrix the node would stay permanently offset by a stale sample.
    #[test]
    fn allocate_layers_live_identity_retires_a_baked_transform() {
        let mut live: HashMap<usize, ComputedTransform3D> = HashMap::new();
        live.insert(1, ComputedTransform3D::IDENTITY);
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(
            &dlist(vec![
                DisplayListItem::PushReferenceFrame {
                    transform_key: TransformKey { id: 1 },
                    initial_transform: scale(2.0),
                    bounds: wlr(0.0, 0.0, 20.0, 20.0),
                },
                DisplayListItem::PopReferenceFrame,
            ]),
            1.0,
            &live,
            &HashMap::new(),
        );
        assert_eq!(
            c.layers.len(),
            1,
            "a settled animation must not keep its layer"
        );
    }

    /// Push/pop pairing must not be inferred from the transform VALUE.
    ///
    /// Allocation skips identity frames, and the pop arm used to decide whether
    /// to pop by asking whether the top layer's transform was non-identity — so
    /// an identity frame nested inside a moved one popped the PARENT, and every
    /// item after it composited into the wrong layer. A FLIP passes through
    /// identity exactly (at rest, and at the instant it settles), so this is
    /// reachable in normal playback rather than only by a hand-built list.
    /// The opacity twin of the live-transform pins: a keyed group's LIVE
    /// value decides promotion, in both directions, and pop pairing is by
    /// recorded decision.
    ///
    /// An enter/exit fade binds `opacity_key` while the BAKED value is 1.0 —
    /// so without the live lookup a mid-fade group allocated no layer at all
    /// (the fade was invisible), and once the fade settles at exactly 1.0 the
    /// old value-testing pop arm popped the PARENT instead of the group.
    #[test]
    fn allocate_layers_live_opacity_decides_promotion_both_directions() {
        use azul_core::resources::OpacityKey;
        let key = OpacityKey { id: 5 };
        let group = |baked: f32| {
            dlist(vec![
                DisplayListItem::PushOpacity {
                    bounds: wlr(0.0, 0.0, 20.0, 20.0),
                    opacity: baked,
                    opacity_key: Some(key),
                    mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
                },
                opaque_rect(0.0, 0.0, 5.0, 5.0),
                DisplayListItem::PopOpacity,
            ])
        };
        let no_t: HashMap<usize, ComputedTransform3D> = HashMap::new();

        // Mid-fade: baked 1.0, live 0.4 — the group MUST get a layer at the
        // live value.
        let mut live_o: HashMap<usize, f32> = HashMap::new();
        live_o.insert(5, 0.4);
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(&group(1.0), 1.0, &no_t, &live_o);
        assert_eq!(c.layers.len(), 2, "a mid-fade keyed group needs a layer");
        let l = c.layers.values().find(|l| l.id != c.root_layer).unwrap();
        assert!(
            (l.opacity - 0.4).abs() < 0.001,
            "layer must carry the LIVE opacity"
        );

        // Settled fade: live 1.0 beats baked 0.5 — no layer.
        let mut live_one: HashMap<usize, f32> = HashMap::new();
        live_one.insert(5, 1.0);
        let mut c2 = CompositorState::new(64, 64);
        c2.allocate_layers_from_display_list(&group(0.5), 1.0, &no_t, &live_one);
        assert_eq!(c2.layers.len(), 1, "a settled fade must not keep its layer");
    }

    /// Pop pairing for opacity groups is by recorded decision: a keyed group
    /// whose live value is exactly 1.0 (a completed fade) allocates nothing,
    /// and its `PopOpacity` must NOT pop the enclosing scaled reference frame.
    #[test]
    fn allocate_layers_completed_fade_does_not_pop_its_moved_parent() {
        use azul_core::resources::OpacityKey;
        let mut live_t: HashMap<usize, ComputedTransform3D> = HashMap::new();
        live_t.insert(1, scale(2.0));
        let mut live_o: HashMap<usize, f32> = HashMap::new();
        live_o.insert(9, 1.0); // the fade has completed

        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(
            &dlist(vec![
                ref_frame(1),
                DisplayListItem::PushOpacity {
                    bounds: wlr(0.0, 0.0, 10.0, 10.0),
                    opacity: 1.0,
                    opacity_key: Some(OpacityKey { id: 9 }),
                    mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
                },
                DisplayListItem::PopOpacity,     // allocated nothing
                opaque_rect(0.0, 0.0, 5.0, 5.0), // still inside the FRAME
                DisplayListItem::PopReferenceFrame,
            ]),
            1.0,
            &live_t,
            &live_o,
        );
        assert_eq!(c.layers.len(), 2, "only the scaled frame gets a layer");
        let frame_id = *c
            .layers
            .get(&c.root_layer)
            .unwrap()
            .children
            .first()
            .unwrap();
        let frame = c.layers.get(&frame_id).unwrap();
        let (start, end) = frame.display_list_range;
        assert!(
            start <= 3 && end > 3,
            "the rect at index 3 sits inside the frame, but its layer spans {start}..{end}"
        );
    }

    #[test]
    fn allocate_layers_identity_child_frame_does_not_pop_its_moved_parent() {
        let mut live: HashMap<usize, ComputedTransform3D> = HashMap::new();
        // Outer: scaled, and moved clear of the rect painted after it.
        let mut outer_matrix = scale(2.0);
        outer_matrix.m[3][0] = 60.0;
        live.insert(1, outer_matrix);
        live.insert(2, ComputedTransform3D::IDENTITY); // inner: at rest

        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(
            &dlist(vec![
                ref_frame(1),
                ref_frame(2),
                DisplayListItem::PopReferenceFrame, // inner — allocated nothing
                opaque_rect(0.0, 0.0, 5.0, 5.0),    // still inside the OUTER frame
                DisplayListItem::PopReferenceFrame, // outer
                opaque_rect(0.0, 0.0, 5.0, 5.0),    // back at the root
            ]),
            1.0,
            &live,
            &HashMap::new(),
        );
        assert_eq!(c.layers.len(), 2, "only the scaled outer frame gets a layer");
        let outer_id = *c
            .layers
            .get(&c.root_layer)
            .unwrap()
            .children
            .first()
            .unwrap();
        let outer = c.layers.get(&outer_id).unwrap();
        let (start, end) = outer.display_list_range;
        assert!(
            start <= 3 && end > 3,
            "the rect at index 3 sits inside the outer frame, but its layer spans {start}..{end}"
        );
    }

    #[test]
    fn allocate_layers_nests_children_under_their_parent() {
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            push_scroll(1, 0.0, 0.0, 40.0, 40.0),
            push_scroll(2, 0.0, 0.0, 20.0, 20.0),
            opaque_rect(0.0, 0.0, 5.0, 5.0),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c.layers.len(), 3);
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(
            root.children.len(),
            1,
            "only the outer frame hangs off the root"
        );
        let outer_id = root.children[0];
        let outer = c.layers.get(&outer_id).unwrap();
        assert_eq!(outer.scroll_id, Some(1));
        assert_eq!(
            outer.children.len(),
            1,
            "the inner frame is a child of the outer one"
        );
        let inner = c.layers.get(&outer.children[0]).unwrap();
        assert_eq!(inner.scroll_id, Some(2));
        assert_eq!(inner.display_list_range, (2, 3));
    }

    #[test]
    fn allocate_layers_is_idempotent_across_frames() {
        let mut c = CompositorState::new(64, 64);
        c.allocate_layers_from_display_list(&layer_soup(), 1.0, &HashMap::new(), &HashMap::new());
        let first = c.layers.len();
        c.allocate_layers_from_display_list(&layer_soup(), 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(
            c.layers.len(),
            first,
            "re-allocating must not leak last frame's layers"
        );
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(
            root.children.len(),
            3,
            "root children are rebuilt, not appended to"
        );
        assert!(
            c.next_layer_id_peek() > first as u64,
            "ids stay monotonic across frames"
        );
    }

    #[test]
    fn allocate_layers_backdrop_filter_starts_transparent() {
        let mut c = CompositorState::new(64, 64);
        let list = dlist(vec![
            DisplayListItem::PushBackdropFilter {
                bounds: wlr(0.0, 0.0, 20.0, 20.0),
                filters: vec![StyleFilter::Invert(PercentageValue::new(100.0))],
            },
            DisplayListItem::PopBackdropFilter,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let l = c
            .layers
            .values()
            .find(|l| l.is_backdrop_filter)
            .expect("backdrop layer");
        assert_eq!(
            at(&l.pixbuf, 0, 0),
            [0, 0, 0, 0],
            "an empty backdrop-filter box must not blit opaque white over the backdrop"
        );

        // With no filters at all it is NOT a backdrop layer.
        let mut c2 = CompositorState::new(64, 64);
        let empty = dlist(vec![
            DisplayListItem::PushBackdropFilter {
                bounds: wlr(0.0, 0.0, 20.0, 20.0),
                filters: Vec::new(),
            },
            DisplayListItem::PopBackdropFilter,
        ]);
        c2.allocate_layers_from_display_list(&empty, 1.0, &HashMap::new(), &HashMap::new());
        assert_eq!(c2.layers.len(), 1, "no filters → no layer");
    }

    // ============================== compute_damage ===========================

    #[test]
    fn compute_damage_with_no_dirty_nodes_is_a_noop() {
        let mut c = CompositorState::new(64, 64);
        c.compute_damage(&BTreeSet::new(), &[], &[], &[]);
        assert!(c.layers.get(&c.root_layer).unwrap().damage.is_empty());
    }

    #[test]
    fn compute_damage_ignores_out_of_range_node_indices() {
        let mut c = CompositorState::new(64, 64);
        let dirty: BTreeSet<usize> = [0usize, 5, usize::MAX].into_iter().collect();
        // Every slice is empty → every index is out of range → guarded, no panic.
        c.compute_damage(&dirty, &[], &[], &[]);
        assert!(c.layers.get(&c.root_layer).unwrap().damage.is_empty());
    }

    #[test]
    fn compute_damage_covers_the_old_and_the_new_position() {
        let mut c = CompositorState::new(64, 64);
        let dirty: BTreeSet<usize> = [0usize].into_iter().collect();
        let old = [LogicalPosition::new(0.0, 0.0)];
        let new = [LogicalPosition::new(20.0, 20.0)];
        let rects = [lr(0.0, 0.0, 10.0, 10.0)];
        c.compute_damage(&dirty, &old, &new, &rects);
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(
            root.damage.len(),
            2,
            "a moved node damages where it was AND where it is"
        );
        assert!(root.composite_dirty);
        assert!(root.damage.iter().any(|d| d.origin.x == 0.0));
        assert!(root.damage.iter().any(|d| d.origin.x == 20.0));
    }

    #[test]
    fn compute_damage_with_nan_positions_does_not_leak_nan() {
        // `rect_intersection` uses f32::max/min, which IGNORE NaN — so a NaN
        // node degrades to whole-layer damage (conservative) rather than to
        // `None`. Either way, no NaN may reach a damage rect: a NaN rect would
        // silently rasterise to nothing and the node would never repaint.
        let mut c = CompositorState::new(64, 64);
        let dirty: BTreeSet<usize> = [0usize].into_iter().collect();
        let nan = [LogicalPosition::new(f32::NAN, f32::NAN)];
        let rects = [lr(0.0, 0.0, f32::NAN, f32::NAN)];
        c.compute_damage(&dirty, &nan, &nan, &rects);
        let root = c.layers.get(&c.root_layer).unwrap();
        for d in &root.damage {
            assert!(
                d.origin.x.is_finite()
                    && d.origin.y.is_finite()
                    && d.size.width.is_finite()
                    && d.size.height.is_finite(),
                "NaN must not leak into a damage rect, got {d:?}"
            );
        }
    }

    #[test]
    fn compute_damage_clips_to_the_layer_bounds() {
        let mut c = CompositorState::new(64, 64);
        let dirty: BTreeSet<usize> = [0usize].into_iter().collect();
        let pos = [LogicalPosition::new(60.0, 60.0)];
        let rects = [lr(0.0, 0.0, 100.0, 100.0)];
        c.compute_damage(&dirty, &pos, &pos, &rects);
        let root = c.layers.get(&c.root_layer).unwrap();
        for d in &root.damage {
            assert!(
                d.origin.x + d.size.width <= 64.0 && d.origin.y + d.size.height <= 64.0,
                "damage must be clipped to the layer, got {d:?}"
            );
        }
    }

    // ============================== render_layers / composite_frame ==========

    #[test]
    fn render_layers_on_an_empty_display_list_is_ok() {
        let mut c = CompositorState::new(8, 8);
        let list = dlist(vec![]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        assert!(c
            .render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .is_ok());
    }

    #[test]
    fn render_layers_paints_a_rect_into_the_root_pixbuf() {
        let mut c = CompositorState::new(16, 16);
        let list = dlist(vec![rect_item(
            0.0,
            0.0,
            16.0,
            16.0,
            ColorU {
                r: 0,
                g: 0,
                b: 255,
                a: 255,
            },
        )]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(at(&root.pixbuf, 8, 8), [0, 0, 255, 255]);

        let mut out = AzulPixmap::new(16, 16).unwrap();
        out.fill(0, 0, 0, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(
            at(&out, 8, 8),
            [0, 0, 255, 255],
            "the root layer is blitted 1:1"
        );
    }

    #[test]
    fn render_layers_survives_degenerate_dpi_factors() {
        // A non-finite / non-positive scale makes every rect un-rasterisable;
        // the renderer must skip it and still return Ok with a cleared root.
        for dpi in [0.0_f32, -1.0, f32::NAN, f32::INFINITY] {
            let mut c = CompositorState::new(8, 8);
            let list = dlist(vec![rect_item(
                0.0,
                0.0,
                8.0,
                8.0,
                ColorU {
                    r: 0,
                    g: 0,
                    b: 255,
                    a: 255,
                },
            )]);
            c.allocate_layers_from_display_list(&list, dpi, &HashMap::new(), &HashMap::new());
            let (rr, mut gc, st) = render_deps();
            assert!(
                c.render_layers(&list, dpi, &rr, &test_font_manager(), &mut gc, &st)
                    .is_ok(),
                "dpi {dpi} must not error or panic"
            );
            let root = c.layers.get(&c.root_layer).unwrap();
            assert_eq!(
                at(&root.pixbuf, 4, 4),
                [255, 255, 255, 255],
                "dpi {dpi} rasterises nothing — the root stays cleared to white"
            );
        }
    }

    #[test]
    fn render_layers_skips_a_layer_range_past_the_end_of_the_list() {
        let mut c = CompositorState::new(8, 8);
        let list = dlist(vec![opaque_rect(0.0, 0.0, 8.0, 8.0)]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        // Simulate a stale range left over from a longer display list.
        let root_id = c.root_layer;
        c.layers.get_mut(&root_id).unwrap().display_list_range = (999, 1000);
        let (rr, mut gc, st) = render_deps();
        assert!(
            c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
                .is_ok(),
            "an out-of-range range must be skipped, not indexed"
        );
    }

    #[test]
    fn render_layers_clamps_a_range_that_overruns_the_list() {
        let mut c = CompositorState::new(8, 8);
        let list = dlist(vec![rect_item(
            0.0,
            0.0,
            8.0,
            8.0,
            ColorU {
                r: 0,
                g: 255,
                b: 0,
                a: 255,
            },
        )]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let root_id = c.root_layer;
        c.layers.get_mut(&root_id).unwrap().display_list_range = (0, 9999);
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let root = c.layers.get(&c.root_layer).unwrap();
        assert_eq!(
            at(&root.pixbuf, 4, 4),
            [0, 255, 0, 255],
            "end is clamped to items.len()"
        );
    }

    #[test]
    fn composite_frame_handles_degenerate_dpi_and_undersized_output() {
        let mut c = CompositorState::new(16, 16);
        let list = dlist(vec![]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();

        for dpi in [0.0_f32, -1.0, f32::NAN] {
            let mut out = AzulPixmap::new(16, 16).unwrap();
            out.fill(0, 0, 0, 255);
            c.composite_frame(&mut out, dpi);
            assert_eq!(
                at(&out, 0, 0),
                [255, 255, 255, 255],
                "root blit ignores dpi {dpi}"
            );
        }

        // Output smaller than the root layer: the blit must clip, not panic.
        let mut small = AzulPixmap::new(4, 4).unwrap();
        small.fill(0, 0, 0, 255);
        c.composite_frame(&mut small, 1.0);
        assert_eq!(at(&small, 3, 3), [255, 255, 255, 255]);
    }

    #[test]
    fn composite_frame_applies_layer_opacity() {
        let mut c = CompositorState::new(16, 16);
        let list = dlist(vec![
            DisplayListItem::PushOpacity {
                bounds: wlr(0.0, 0.0, 16.0, 16.0),
                opacity: 0.0, // fully transparent group
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(
                0.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 255,
                    g: 0,
                    b: 0,
                    a: 255,
                },
            ),
            DisplayListItem::PopOpacity,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(16, 16).unwrap();
        out.fill(0, 0, 0, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(
            at(&out, 8, 8),
            [255, 255, 255, 255],
            "an opacity-0 layer must contribute nothing over the white root"
        );
    }

    /// The compositor's layer for a turned frame reaches as far as the
    /// frame's content paints, as the rasterizer's surface does: a box's
    /// shadow outside the box is scaled with it.
    #[test]
    fn a_composited_scaled_frame_keeps_the_shadow_its_box_casts_outside_it() {
        let half = azul_core::transform::ComputedTransform3D {
            m: [
                [0.5, 0.0, 0.0, 0.0],
                [0.0, 0.5, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        };
        let mut c = CompositorState::new(24, 24);
        let list = dlist(vec![
            DisplayListItem::PushReferenceFrame {
                transform_key: TransformKey { id: 1 },
                initial_transform: half,
                bounds: wlr(4.0, 4.0, 8.0, 8.0),
            },
            DisplayListItem::BoxShadow {
                bounds: wlr(4.0, 4.0, 8.0, 8.0),
                shadow: azul_css::props::style::box_shadow::StyleBoxShadow {
                    offset_x: azul_css::props::basic::pixel::PixelValueNoPercent {
                        inner: azul_css::props::basic::pixel::PixelValue::px(6.0),
                    },
                    offset_y: azul_css::props::basic::pixel::PixelValueNoPercent {
                        inner: azul_css::props::basic::pixel::PixelValue::px(6.0),
                    },
                    blur_radius: azul_css::props::basic::pixel::PixelValueNoPercent {
                        inner: azul_css::props::basic::pixel::PixelValue::px(0.0),
                    },
                    spread_radius: azul_css::props::basic::pixel::PixelValueNoPercent {
                        inner: azul_css::props::basic::pixel::PixelValue::px(0.0),
                    },
                    color: ColorU {
                        r: 0,
                        g: 0,
                        b: 0,
                        a: 255,
                    },
                    clip_mode: azul_css::props::style::box_shadow::BoxShadowClipMode::Outset,
                },
                border_radius: BorderRadius::default(),
            },
            rect_item(
                4.0,
                4.0,
                8.0,
                8.0,
                ColorU {
                    r: 255,
                    g: 255,
                    b: 255,
                    a: 255,
                },
            ),
            DisplayListItem::PopReferenceFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(24, 24).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        assert!(
            at(&out, 10, 10)[0] < 64,
            "the scaled shadow past the box is {:?}, not shadow-dark",
            at(&out, 10, 10)
        );
    }

    /// A scroll frame inside a rounded clip shows the clip's round corners,
    /// as the rasterizer paints them in place. Promoted, the frame was
    /// composited through a rectangle and its content filled the corners.
    #[test]
    fn a_scroll_frame_in_a_rounded_clip_keeps_the_clips_corners() {
        let mut c = CompositorState::new(32, 32);
        let round = BorderRadius {
            top_left: 8.0,
            top_right: 8.0,
            bottom_left: 8.0,
            bottom_right: 8.0,
        };
        let list = dlist(vec![
            DisplayListItem::PushClip {
                bounds: wlr(4.0, 4.0, 24.0, 24.0),
                border_radius: round,
            },
            push_scroll(9, 4.0, 4.0, 24.0, 24.0),
            rect_item(
                4.0,
                4.0,
                24.0,
                24.0,
                ColorU {
                    r: 0,
                    g: 200,
                    b: 0,
                    a: 255,
                },
            ),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopClip,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(32, 32).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(
            at(&out, 5, 5),
            [255, 255, 255, 255],
            "the clip's top-left corner, outside its arc, is painted {:?}",
            at(&out, 5, 5)
        );
        assert_eq!(at(&out, 16, 16)[1], 200, "the frame's content shows inside the clip");
    }

    /// `mix-blend-mode: multiply` (a `PushOpacity` that blends): the group's
    /// yellow over the cyan below it is green where they overlap, as two inks
    /// overprinted; beside the backdrop the yellow is itself. Also inside a
    /// scroll frame promoted to a layer of its own, whose pixbuf is seeded
    /// with what is below it.
    #[test]
    fn a_multiply_group_multiplies_with_the_pixels_below_it() {
        use azul_css::props::style::effects::StyleMixBlendMode;
        let cyan = ColorU {
            r: 0,
            g: 255,
            b: 255,
            a: 255,
        };
        let yellow = ColorU {
            r: 255,
            g: 255,
            b: 0,
            a: 255,
        };
        let group = |opacity: f32| {
            vec![
                DisplayListItem::PushOpacity {
                    bounds: wlr(8.0, 0.0, 24.0, 32.0),
                    opacity,
                    opacity_key: None,
                    mix_blend_mode: StyleMixBlendMode::Multiply,
                },
                rect_item(8.0, 0.0, 24.0, 32.0, yellow),
                DisplayListItem::PopOpacity,
            ]
        };
        let draw = |items: Vec<DisplayListItem>| {
            let mut c = CompositorState::new(32, 32);
            let list = dlist(items);
            c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
            let (rr, mut gc, st) = render_deps();
            c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
                .unwrap();
            let mut out = AzulPixmap::new(32, 32).unwrap();
            out.fill(255, 255, 255, 255);
            c.composite_frame(&mut out, 1.0);
            out
        };

        let mut items = vec![rect_item(0.0, 0.0, 16.0, 32.0, cyan)];
        items.extend(group(1.0));
        let out = draw(items);
        assert_eq!(at(&out, 4, 16), [0, 255, 255, 255], "the backdrop alone");
        assert_eq!(at(&out, 12, 16), [0, 255, 0, 255], "cyan x yellow");
        assert_eq!(at(&out, 24, 16), [255, 255, 0, 255], "yellow x white");

        // At opacity 0.5 the product is mixed half and half with the cyan.
        let mut items = vec![rect_item(0.0, 0.0, 16.0, 32.0, cyan)];
        items.extend(group(0.5));
        let out = draw(items);
        let half = at(&out, 12, 16);
        assert!(
            half[0] <= 1 && half[1] == 255 && (126..=129).contains(&half[2]),
            "{half:?}"
        );

        // Inside a scroll frame, a layer of its own: still the pixels below.
        let mut items = vec![
            rect_item(0.0, 0.0, 16.0, 32.0, cyan),
            push_scroll(7, 4.0, 4.0, 24.0, 24.0),
        ];
        items.extend(group(1.0));
        items.push(DisplayListItem::PopScrollFrame);
        let out = draw(items);
        assert_eq!(
            at(&out, 12, 16),
            [0, 255, 0, 255],
            "cyan x yellow in a scroll frame"
        );
        assert_eq!(at(&out, 24, 16), [255, 255, 0, 255]);
    }

    /// A scroll frame inside an opacity group is a layer of its own, seeded
    /// with the group's pixels under it - the translucent box it scrolls in.
    /// Composited over the group, that box counted twice inside the frame's
    /// window: blue (30, 30, 200) at alpha 160 at opacity 0.7, over white,
    /// came out (119, 119, 221) there and (156, 156, 231) beside it.
    #[test]
    fn a_scroll_frame_in_an_opacity_group_shows_the_box_behind_it_once() {
        let mut c = CompositorState::new(32, 32);
        let list = dlist(vec![
            DisplayListItem::PushOpacity {
                bounds: wlr(0.0, 0.0, 32.0, 32.0),
                opacity: 0.7,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(
                0.0,
                0.0,
                32.0,
                32.0,
                ColorU {
                    r: 30,
                    g: 30,
                    b: 200,
                    a: 160,
                },
            ),
            push_scroll(7, 8.0, 8.0, 16.0, 16.0),
            rect_item(
                20.0,
                20.0,
                4.0,
                4.0,
                ColorU {
                    r: 0,
                    g: 200,
                    b: 0,
                    a: 255,
                },
            ),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopOpacity,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(32, 32).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(
            at(&out, 12, 12),
            at(&out, 2, 2),
            "inside the scroll frame the box behind it is {:?}, beside the frame {:?}",
            at(&out, 12, 12),
            at(&out, 2, 2)
        );
    }

    /// A composited opacity group blends a translucent box once with each
    /// alpha, as the rasterizer's in-place group does: blue (30, 30, 200) at
    /// alpha 160 in a group at opacity 0.7, over white, lands at about
    /// (156, 156, 231). The layer holds each colour already multiplied by its
    /// alpha; read as a straight colour it came out at 198 blue.
    #[test]
    fn a_composited_group_keeps_the_colour_of_a_translucent_box() {
        let mut c = CompositorState::new(16, 16);
        let list = dlist(vec![
            DisplayListItem::PushOpacity {
                bounds: wlr(0.0, 0.0, 16.0, 16.0),
                opacity: 0.7,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect_item(
                0.0,
                0.0,
                16.0,
                16.0,
                ColorU {
                    r: 30,
                    g: 30,
                    b: 200,
                    a: 160,
                },
            ),
            DisplayListItem::PopOpacity,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(16, 16).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        let [red, _, blue, alpha] = at(&out, 8, 8);
        assert!(
            (i32::from(blue) - 231).abs() <= 2 && (i32::from(red) - 156).abs() <= 2 && alpha == 255,
            "the box in the composited group is {:?}, not about (156, 156, 231, 255)",
            at(&out, 8, 8)
        );
    }

    /// CSS opacity is a GROUP effect: it applies to the element and to
    /// everything painted inside it (CSS Color 4, `opacity`). A layer nested
    /// in an opacity group - a transformed descendant, a scroll frame, an
    /// inner group - is composited THROUGH the group, never straight onto the
    /// output. Flora's unchecked check box is an opacity-0 mark around a
    /// rotated tick, and the tick - a layer of its own - showed through.
    #[test]
    fn a_layer_inside_an_opacity_group_is_composited_through_the_group() {
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        for opacity in [0.0_f32, 0.5] {
            let mut c = CompositorState::new(16, 16);
            let list = dlist(vec![
                DisplayListItem::PushOpacity {
                    bounds: wlr(0.0, 0.0, 16.0, 16.0),
                    opacity,
                    opacity_key: None,
                    mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
                },
                DisplayListItem::PushReferenceFrame {
                    transform_key: TransformKey { id: 1 },
                    initial_transform: scale(2.0),
                    bounds: wlr(0.0, 0.0, 8.0, 8.0),
                },
                rect_item(0.0, 0.0, 8.0, 8.0, red),
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopOpacity,
            ]);
            c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
            let (rr, mut gc, st) = render_deps();
            c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
                .unwrap();
            let mut out = AzulPixmap::new(16, 16).unwrap();
            out.fill(0, 0, 0, 255);
            c.composite_frame(&mut out, 1.0);
            let px = at(&out, 8, 8);
            if opacity == 0.0 {
                assert_eq!(
                    px,
                    [255, 255, 255, 255],
                    "an opacity-0 group hides the layer inside it"
                );
            } else {
                assert!(
                    px[0] > 240 && (100..160).contains(&px[1]) && (100..160).contains(&px[2]),
                    "a half-opacity group shows the layer inside it at half: {px:?}"
                );
            }
        }
    }

    // ================= windowed structural display-list damage ===============

    /// THE CLASS (dl_text_patch on ubuntu, 2026-08-24): retyping a
    /// paragraph's text so it wraps to one more line emits one more Text
    /// item; the item-count check bailed the whole diff to a FULL repaint —
    /// font-metrics dependent, so green on macOS and red on DejaVu. A
    /// localized structural change now damages the changed middle window.
    #[test]
    fn a_changed_item_count_damages_the_changed_window_not_the_full_frame() {
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let blue = ColorU {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        let old = dlist(vec![
            rect_item(0.0, 0.0, 100.0, 10.0, red),
            rect_item(0.0, 20.0, 100.0, 10.0, red),
            rect_item(0.0, 500.0, 100.0, 10.0, red),
        ]);
        let new = dlist(vec![
            rect_item(0.0, 0.0, 100.0, 10.0, red),
            rect_item(0.0, 20.0, 100.0, 10.0, blue),
            rect_item(0.0, 32.0, 100.0, 10.0, blue), // the inserted "new line"
            rect_item(0.0, 500.0, 100.0, 10.0, red),
        ]);
        let off = ScrollOffsetMap::new();
        let damage = compute_display_list_damage(&old, &new, &off, &off)
            .expect("a localized insertion must yield rect damage, not a full repaint");
        assert!(!damage.is_empty());
        for r in &damage {
            assert!(
                r.origin.y >= 19.0 && r.origin.y + r.size.height <= 43.0,
                "damage stays in the changed window (the shared prefix/suffix are untouched): \
                 {r:?}"
            );
        }
    }

    /// Structure in the changed window is not paint.
    ///
    /// The window runs from the first differing item to the last, so items
    /// that did not change at all fall inside it whenever something earlier
    /// did. A `PushClip` or `PushScrollFrame` is the costly case: it is as
    /// wide as the box it clips and it rasterises nothing, so counting its
    /// bounds as damage makes the result as wide as the container however
    /// little actually changed.
    ///
    /// MEASURED on the text area that `enter_mid_text_repaints_every_shifted_line`
    /// drives: pressing Enter changed the scrollbar's thumb, which stopped
    /// the prefix two items early, and the identical `PushClip` and
    /// `PushScrollFrame` behind it widened 64px of moved text to the field's
    /// full 392px. The paired path already says this - a stacking context is
    /// metadata, a scroll frame is an offset - and the windowed fallback
    /// skipped only hit areas and text metadata.
    #[test]
    fn structure_in_the_changed_window_is_not_damage() {
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let blue = ColorU {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        };
        // A WIDE clip around narrow content, identical in both frames. Only
        // the first rect and the inserted line differ.
        let clip = || DisplayListItem::PushClip {
            bounds: wlr(0.0, 0.0, 400.0, 100.0),
            border_radius: BorderRadius::default(),
        };
        let old = dlist(vec![
            rect_item(0.0, 0.0, 10.0, 10.0, red),
            clip(),
            rect_item(0.0, 20.0, 10.0, 10.0, red),
            DisplayListItem::PopClip,
            rect_item(0.0, 500.0, 10.0, 10.0, red),
        ]);
        let new = dlist(vec![
            rect_item(0.0, 0.0, 10.0, 10.0, blue),
            clip(),
            rect_item(0.0, 20.0, 10.0, 10.0, blue),
            rect_item(0.0, 32.0, 10.0, 10.0, blue),
            DisplayListItem::PopClip,
            rect_item(0.0, 500.0, 10.0, 10.0, red),
        ]);
        let off = ScrollOffsetMap::new();
        let damage = compute_display_list_damage(&old, &new, &off, &off)
            .expect("a localized insertion must yield rect damage, not a full repaint");
        assert!(!damage.is_empty(), "the changed rects must be damaged");
        let widest = damage
            .iter()
            .map(|r| r.size.width)
            .fold(0.0_f32, f32::max);
        assert!(
            widest <= 20.0,
            "the clip paints nothing, so nothing may be as wide as it is: {damage:?}"
        );
    }

    /// The fallback maps the changed window through the scroll stack, and a frame whose offset
    /// changed with the structure is in the changed window: its items are damaged where they were
    /// and where they are, no full repaint. The frame is 200 tall: a bar that scrolled to y = 60
    /// shows in it. In a frame of 50 it would lie under the clip and show nothing, and no damage
    /// would be due there.
    #[test]
    fn windowed_damage_respects_scroll_offsets() {
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let old = dlist(vec![
            push_scroll(1, 0.0, 0.0, 100.0, 200.0),
            rect_item(0.0, 100.0, 100.0, 10.0, red),
            DisplayListItem::PopScrollFrame,
        ]);
        let new = dlist(vec![
            push_scroll(1, 0.0, 0.0, 100.0, 200.0),
            rect_item(0.0, 100.0, 100.0, 10.0, red),
            rect_item(0.0, 112.0, 100.0, 10.0, red),
            DisplayListItem::PopScrollFrame,
        ]);
        let mut off = ScrollOffsetMap::new();
        off.insert(1, (0.0, 90.0));
        let damage = compute_display_list_damage(&old, &new, &off, &off)
            .expect("insertion inside an (unchanged) scrolled frame yields rects");
        assert!(
            damage.iter().any(|r| (r.origin.y - 22.0).abs() < 1.0),
            "content coords minus the 90px scroll offset: {damage:?}"
        );

        let mut moved = ScrollOffsetMap::new();
        moved.insert(1, (0.0, 40.0));
        let damage = compute_display_list_damage(&old, &new, &off, &moved)
            .expect("a structural change while the offsets changed is damaged item by item");
        let at = |y: f32| damage.iter().any(|r| r.origin.y <= y && y <= r.origin.y + r.size.height);
        assert!(at(15.0), "the first bar where it was (100 - 90): {damage:?}");
        assert!(at(65.0), "the first bar where it is (100 - 40): {damage:?}");
        assert!(at(77.0), "the bar that was added (112 - 40): {damage:?}");
    }

    // ===================== nested scroll-frame compositing ===================

    /// A `PushClip` WRAPPING a nested layer joins the chain: the layer's
    /// pixels stay inside the clip at composite time (item-level clipping
    /// inside one layer was always handled by the rasterizer; the layer
    /// boundary was the hole).
    #[test]
    fn a_push_clip_wrapping_a_nested_layer_clips_it_at_composite() {
        let mut c = CompositorState::new(64, 64);
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let list = dlist(vec![
            DisplayListItem::PushClip {
                bounds: wlr(10.0, 10.0, 20.0, 20.0),
                border_radius: BorderRadius::default(),
            },
            push_scroll(1, 10.0, 10.0, 40.0, 40.0),
            rect_item(10.0, 10.0, 40.0, 40.0, red),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopClip,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(64, 64).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(
            at(&out, 25, 25),
            [255, 0, 0, 255],
            "inside the wrapping clip"
        );
        assert_eq!(
            at(&out, 35, 15),
            [255, 255, 255, 255],
            "the scroll layer's pixels outside the WRAPPING PushClip are clipped"
        );
        assert_eq!(at(&out, 15, 35), [255, 255, 255, 255], "both axes");
    }

    /// THE CLASS (AzWidgets TextArea, 2026-08-24): a layer nested inside a
    /// NON-root layer composited at parent origin + its own absolute origin —
    /// every ancestor origin double-counted — so its pixels landed below and
    /// right of where layout and hit-testing put them.
    #[test]
    fn a_nested_scroll_frame_composites_parent_relative_not_double_offset() {
        let mut c = CompositorState::new(64, 64);
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let list = dlist(vec![
            push_scroll(1, 10.0, 10.0, 40.0, 40.0),
            push_scroll(2, 20.0, 20.0, 20.0, 20.0),
            rect_item(20.0, 20.0, 20.0, 20.0, red),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, st) = render_deps();
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(64, 64).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        assert_eq!(
            at(&out, 22, 22),
            [255, 0, 0, 255],
            "the nested frame's rect paints at its LAYOUT position (20..40)"
        );
        assert_eq!(
            at(&out, 48, 48),
            [255, 255, 255, 255],
            "…and NOT at the double-offset position (30..50) the old absolute placement produced"
        );
    }

    /// Scrolling the OUTER frame must move a nested frame's pixels with the
    /// content, and clip them at the outer frame's edge — the nested layer's
    /// pixels do not live in the outer layer's backing, so both effects come
    /// from the composite step alone.
    #[test]
    fn scrolling_the_outer_frame_moves_and_clips_the_nested_frame() {
        let mut c = CompositorState::new(64, 64);
        let red = ColorU {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        };
        let list = dlist(vec![
            push_scroll(1, 10.0, 10.0, 40.0, 40.0),
            push_scroll(2, 20.0, 20.0, 20.0, 20.0),
            rect_item(20.0, 20.0, 20.0, 20.0, red),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
        ]);
        c.allocate_layers_from_display_list(&list, 1.0, &HashMap::new(), &HashMap::new());
        let (rr, mut gc, _st) = render_deps();
        let mut offsets = ScrollOffsetMap::new();
        offsets.insert(1, (0.0, 15.0));
        let st = CpuRenderState::new(offsets);
        c.render_layers(&list, 1.0, &rr, &test_font_manager(), &mut gc, &st)
            .unwrap();
        let mut out = AzulPixmap::new(64, 64).unwrap();
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        // The rect's visual band moves from y 20..40 to y 5..25, clipped by
        // the outer frame's rect to y 10..25.
        assert_eq!(
            at(&out, 22, 12),
            [255, 0, 0, 255],
            "scrolling the outer frame moves the nested frame's pixels up"
        );
        assert_eq!(
            at(&out, 22, 8),
            [255, 255, 255, 255],
            "…and the part scrolled past the outer frame's top edge is CLIPPED"
        );
        assert_eq!(
            at(&out, 22, 30),
            [255, 255, 255, 255],
            "…and the vacated band below is no longer red"
        );
    }

    // ============================== render_display_list_range ================

    #[test]
    fn render_range_with_start_after_end_is_ok() {
        let list = dlist(vec![opaque_rect(0.0, 0.0, 4.0, 4.0)]);
        let mut p = solid(4, 4, [255, 255, 255, 255]);
        let (rr, mut gc, st) = render_deps();
        let r = render_display_list_range(
            &list,
            &mut p,
            5,
            2,
            &[],
            0.0,
            0.0,
            1.0,
            &rr,
            &test_font_manager(),
            &mut gc,
            &st,
            false,
        );
        assert!(
            r.is_ok(),
            "an inverted range is an empty range, not a panic"
        );
        assert_eq!(at(&p, 0, 0), [255, 255, 255, 255], "nothing was drawn");
    }

    #[test]
    fn render_range_honours_skip_ranges() {
        let list = dlist(vec![rect_item(
            0.0,
            0.0,
            4.0,
            4.0,
            ColorU {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
        )]);
        let mut p = solid(4, 4, [255, 255, 255, 255]);
        let (rr, mut gc, st) = render_deps();
        render_display_list_range(
            &list,
            &mut p,
            0,
            1,
            &[(0, 1)],
            0.0,
            0.0,
            1.0,
            &rr,
            &test_font_manager(),
            &mut gc,
            &st,
            false,
        )
        .unwrap();
        assert_eq!(
            at(&p, 2, 2),
            [255, 255, 255, 255],
            "an item claimed by a child layer must not be drawn twice"
        );
    }
}

// ============================================================================
// A group inside a turned frame that is painted in place is turned with it
// (LANE-AZ-1)
// ============================================================================
//
// `an_incremental_cpu_frame_matches_a_full_redraw` (layout/tests), seed 25
// frame 4: a box turned 12 degrees with `overflow: hidden` and a child that
// sticks out of it. The list paints a later box over the turned box's extent,
// so the turned frame is painted in place (the rasteriser turns it in a surface
// of its own); the child's scroll frame is painted over by nothing, so the walk
// made a LAYER of it - a child of the root layer, composited around the frame
// and without its turn: the child came out axis-aligned and clipped by the box's
// unturned clip, 261 px away from what the incremental raster paints (CSS
// turns the child with its box). The frame in these lists is turned about the
// frame's origin (a matrix without a translation), the later box overlaps the
// frame's turned extent but not the group's, and the pixel `PROBE` is inside the
// frame's background and inside the group's UNTURNED place.
#[cfg(test)]
mod lane_az_1_a_group_inside_a_turned_frame {
    use std::collections::HashMap;

    use azul_core::{
        resources::{RendererResources, TransformKey},
        transform::ComputedTransform3D,
    };
    use azul_css::props::basic::color::ColorU;

    use super::*;
    use crate::{
        cpurender::{CpuRenderState, ScrollOffsetMap},
        solver3::display_list::{BorderRadius, DisplayList, DisplayListItem, WindowLogicalRect},
    };

    const W: u32 = 200;
    const H: u32 = 140;
    /// Inside the turned frame's blue background (its top edge is at y = 44.9
    /// here) and inside the green group's unturned place, (100, 40)-(150, 80);
    /// the turned green group's top edge is at y = 55.1 over it.
    const PROBE: (u32, u32) = (110, 50);

    fn wlr(x: f32, y: f32, w: f32, h: f32) -> WindowLogicalRect {
        LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h)).into()
    }

    fn rect(x: f32, y: f32, w: f32, h: f32, [r, g, b]: [u8; 3]) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: wlr(x, y, w, h),
            color: ColorU { r, g, b, a: 255 },
            border_radius: BorderRadius::default(),
        }
    }

    const WHITE: [u8; 3] = [255, 255, 255];
    const BLUE: [u8; 3] = [0, 0, 255];
    const GREEN: [u8; 3] = [0, 200, 0];
    const MAGENTA: [u8; 3] = [255, 0, 255];

    /// A frame at `bounds` turned by `degrees` about its origin (the matrix has
    /// no translation).
    fn turned(key: usize, degrees: f32, bounds: WindowLogicalRect) -> DisplayListItem {
        let (s, c) = degrees.to_radians().sin_cos();
        DisplayListItem::PushReferenceFrame {
            transform_key: TransformKey { id: key },
            initial_transform: ComputedTransform3D {
                m: [
                    [c, s, 0.0, 0.0],
                    [-s, c, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            },
            bounds,
        }
    }

    /// A frame at `bounds` scaled by `by` about its origin.
    fn scaled(key: usize, by: f32, bounds: WindowLogicalRect) -> DisplayListItem {
        DisplayListItem::PushReferenceFrame {
            transform_key: TransformKey { id: key },
            initial_transform: ComputedTransform3D {
                m: [
                    [by, 0.0, 0.0, 0.0],
                    [0.0, by, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            },
            bounds,
        }
    }

    fn list(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList {
            items,
            ..Default::default()
        }
    }

    /// The page: white, a blue box (40, 30)-(160, 90) turned 12 degrees about its
    /// origin, `group` inside it over (100, 40)-(150, 80), and - when
    /// `painted_over` - a magenta box (10, 30)-(45, 90) AFTER the frame. The
    /// magenta box overlaps the frame's turned extent (x 27.5 to 157.4) and not
    /// the group's (x from 88.3), so the list paints over the frame and over
    /// nothing of the group.
    fn page(group: Vec<DisplayListItem>, painted_over: bool) -> DisplayList {
        let mut items = vec![
            rect(0.0, 0.0, W as f32, H as f32, WHITE),
            turned(1, 12.0, wlr(40.0, 30.0, 120.0, 60.0)),
            rect(40.0, 30.0, 120.0, 60.0, BLUE),
        ];
        items.extend(group);
        items.push(DisplayListItem::PopReferenceFrame);
        if painted_over {
            items.push(rect(10.0, 30.0, 35.0, 60.0, MAGENTA));
        }
        list(items)
    }

    fn scroll_group() -> Vec<DisplayListItem> {
        vec![
            DisplayListItem::PushScrollFrame {
                clip_bounds: wlr(100.0, 40.0, 50.0, 40.0),
                content_size: LogicalSize::new(50.0, 400.0),
                scroll_id: 7,
            },
            rect(100.0, 40.0, 50.0, 40.0, GREEN),
            DisplayListItem::PopScrollFrame,
        ]
    }

    fn opacity_group() -> Vec<DisplayListItem> {
        vec![
            DisplayListItem::PushOpacity {
                bounds: wlr(100.0, 40.0, 50.0, 40.0),
                opacity: 0.5,
                opacity_key: None,
                mix_blend_mode: azul_css::props::style::effects::StyleMixBlendMode::Normal,
            },
            rect(100.0, 40.0, 50.0, 40.0, GREEN),
            DisplayListItem::PopOpacity,
        ]
    }

    /// A frame of its own inside the turned one, scaled to half about its origin.
    fn frame_group() -> Vec<DisplayListItem> {
        vec![
            scaled(2, 0.5, wlr(100.0, 40.0, 50.0, 40.0)),
            rect(100.0, 40.0, 50.0, 40.0, GREEN),
            DisplayListItem::PopReferenceFrame,
        ]
    }

    fn font_manager() -> FontManager<FontRef> {
        FontManager::new(rust_fontconfig::FcFontCache::default()).expect("FontManager::new")
    }

    /// The frame painted in full, through the layered compositor, with the
    /// compositor that painted it.
    fn composited(list: &DisplayList) -> (CompositorState, AzulPixmap) {
        let mut c = CompositorState::new(W, H);
        c.allocate_layers_from_display_list(list, 1.0, &HashMap::new(), &HashMap::new());
        let rr = RendererResources::default();
        let mut glyphs = GlyphCache::new();
        let state = CpuRenderState::new(ScrollOffsetMap::new());
        c.render_layers(list, 1.0, &rr, &font_manager(), &mut glyphs, &state)
            .expect("the layers render");
        let mut out = AzulPixmap::new(W, H).expect("a pixmap");
        out.fill(255, 255, 255, 255);
        c.composite_frame(&mut out, 1.0);
        (c, out)
    }

    /// The same list painted the way the incremental raster paints it: the item
    /// walk, the whole window as one damage rect.
    fn repainted(list: &DisplayList) -> AzulPixmap {
        let rr = RendererResources::default();
        let mut glyphs = GlyphCache::new();
        let state = CpuRenderState::new(ScrollOffsetMap::new());
        let mut out = AzulPixmap::new(W, H).expect("a pixmap");
        out.fill(128, 128, 128, 255);
        let whole = LogicalRect::new(
            LogicalPosition::zero(),
            LogicalSize::new(W as f32, H as f32),
        );
        render_display_list_damaged(
            list,
            &mut out,
            1.0,
            &rr,
            &font_manager(),
            &mut glyphs,
            &state,
            &[whole],
        )
        .expect("the damage repaints");
        out
    }

    fn pixel(p: &AzulPixmap, (x, y): (u32, u32)) -> [u8; 4] {
        let i = ((y * p.width() + x) * 4) as usize;
        let d = p.data();
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    }

    fn is_blue([r, g, b, _]: [u8; 4]) -> bool {
        r < 60 && g < 60 && b > 200
    }

    /// Pixels where the two frames differ by more than a rounding.
    fn differing(a: &AzulPixmap, b: &AzulPixmap) -> usize {
        a.data()
            .as_chunks::<4>().0.iter()
            .zip(b.data().as_chunks::<4>().0.iter())
            .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 48))
            .count()
    }

    /// What every test of a group inside the turned frame asks: no layer of its
    /// own (it is painted in place with the frame), the pixel over the group's
    /// unturned place is the frame's background, and the compositor paints the
    /// frame as the incremental raster does.
    fn assert_turned_with_its_frame(what: &str, list: &DisplayList) {
        let (compositor, frame) = composited(list);
        assert_eq!(
            compositor.layers.len(),
            1,
            "{what}: the turned frame is painted in place (the list paints over it), so the \
             group inside it is painted in place with it; a layer of its own is composited \
             around the frame, without the turn"
        );
        let at_probe = pixel(&frame, PROBE);
        assert!(
            is_blue(at_probe),
            "{what}: {PROBE:?} is the frame's background; the group's UNTURNED place shows \
             here when the group is composited without the frame's turn: {at_probe:?}"
        );
        let n = differing(&frame, &repainted(list));
        assert!(
            n <= 40,
            "{what}: the compositor and the incremental raster disagree on {n} pixels"
        );
    }

    /// The scroll frame of `overflow: hidden` (LANE-AZ-1 itself): old, it was a
    /// layer of the root, so the layer count is 2 and the probe is green.
    #[test]
    fn lane_az_1_a_scroll_frame_in_a_turned_frame_painted_over_later_is_turned_with_it() {
        assert_turned_with_its_frame("scroll frame", &page(scroll_group(), true));
    }

    /// The same for an opacity group: old, a layer of the root, composited at
    /// half and around the frame's turn.
    #[test]
    fn lane_az_1_an_opacity_group_in_a_turned_frame_painted_over_later_is_turned_with_it() {
        assert_turned_with_its_frame("opacity group", &page(opacity_group(), true));
    }

    /// The same for a frame of its own inside the turned one: old, a layer of the
    /// root composited through ITS matrix alone (the scale, not the turn).
    #[test]
    fn lane_az_1_a_frame_in_a_turned_frame_painted_over_later_is_turned_with_it() {
        assert_turned_with_its_frame("nested reference frame", &page(frame_group(), true));
    }

    /// Guard: when nothing is painted over the turned frame it is a layer, and a
    /// group inside it is a layer of that layer - composited through the frame's
    /// turn, as before. Only a frame painted in place keeps its groups in place.
    #[test]
    fn lane_az_1_the_groups_of_a_promoted_turned_frame_keep_their_layers() {
        for (what, group) in [
            ("scroll frame", scroll_group()),
            ("opacity group", opacity_group()),
        ] {
            let list = page(group, false);
            let (compositor, frame) = composited(&list);
            assert_eq!(
                compositor.layers.len(),
                3,
                "{what}: the turned frame is a layer (nothing is painted over it) and the \
                 group inside it a layer of that layer"
            );
            let at_probe = pixel(&frame, PROBE);
            assert!(
                is_blue(at_probe),
                "{what}: the group inside the promoted frame is turned with it: {at_probe:?}"
            );
            let n = differing(&frame, &repainted(&list));
            assert!(
                n <= 400,
                "{what}: a layer resampled through the turn and a surface of the rasteriser \
                 differ along the edges only, not by {n} pixels"
            );
        }
    }
}

/// Guards of the 2026-11-21 audit, area A1: the ones that need this file's
/// private items.
#[cfg(test)]
mod audit_a1_tests {
    use super::*;

    /// A 100 x 80 frame whose pixel (x, y) holds (x, y, 7, 255).
    fn numbered() -> AzulPixmap {
        let mut pm = AzulPixmap::new(100, 80).expect("a pixmap");
        for y in 0..80u32 {
            for x in 0..100u32 {
                let i = ((y * 100 + x) * 4) as usize;
                pm.data_mut()[i..i + 4].copy_from_slice(&[x as u8, y as u8, 7, 255]);
            }
        }
        pm
    }

    fn at(pm: &AzulPixmap, x: i32, y: i32) -> (u8, u8) {
        let i = ((y * 100 + x) * 4) as usize;
        (pm.data()[i], pm.data()[i + 1])
    }

    /// A1-09 (f): the move a shift reports is the move it made, as the presenter's contract
    /// asks: the previous frame with the move applied, then the painted strips copied from the
    /// new frame, is the new frame. A clip (10, 10) 60 x 40 scrolled by (12, 0): the content
    /// moves 12 px to the left, so pixel (20, 15) shows what (32, 15) showed; `dst` is the clip
    /// cut to where its source is in the clip, (10, 10) 48 x 40, with dx = -12, dy = 0, and the
    /// strip that came into view is the 13 columns x 57 .. 70 (12 and the one over-covered).
    /// The same for the other seven directions.
    /// Mutations: `dx: px_dx` (the sign), or `dst` the whole clip (its last 12 columns would
    /// read from outside the clip) fail every direction.
    #[test]
    fn the_move_a_shift_reports_is_the_move_it_made() {
        let clip = LogicalRect {
            origin: LogicalPosition { x: 10.0, y: 10.0 },
            size: LogicalSize { width: 60.0, height: 40.0 },
        };
        for delta in [(12.0_f32, 0.0_f32), (-12.0, 0.0), (0.0, 7.0), (0.0, -7.0), (5.0, 3.0), (-5.0, 3.0), (5.0, -3.0), (-5.0, -3.0)] {
            let old = numbered();
            let mut new = numbered();
            let (strips, moved) = scroll_shift_region_moved(&mut new, &clip, delta, delta, 1.0);
            let moved = moved.expect("pixels were moved");
            let (dx, dy) = (-(delta.0 as i32), -(delta.1 as i32));
            assert_eq!((moved.dx, moved.dy), (dx, dy), "delta {delta:?}");
            assert_eq!(
                moved.dst,
                ((10 + dx.max(0)) as u32, (10 + dy.max(0)) as u32, (60 - dx.abs()) as u32, (40 - dy.abs()) as u32),
                "delta {delta:?}: the clip cut to where its source is in the clip"
            );
            assert!(!strips.is_empty(), "delta {delta:?}: a strip came into view");
            // The renderer paints the strips next: stand-in pixels no frame holds.
            for strip in &strips {
                new.fill_rect(strip.origin.x as i32, strip.origin.y as i32, strip.size.width as i32, strip.size.height as i32, 200, 200, 200, 255);
            }
            // The presenter: the frame before, the move, then the painted strips from the frame.
            let mut shown = numbered();
            let (x, y, w, h) = moved.dst;
            for py in y..y + h {
                for px in x..x + w {
                    let from = (((py as i32 - dy) * 100 + (px as i32 - dx)) * 4) as usize;
                    let to = ((py * 100 + px) * 4) as usize;
                    let source = [old.data()[from], old.data()[from + 1], old.data()[from + 2], old.data()[from + 3]];
                    shown.data_mut()[to..to + 4].copy_from_slice(&source);
                }
            }
            for strip in &strips {
                let (sx, sy) = (strip.origin.x as usize, strip.origin.y as usize);
                let (sw, sh) = (strip.size.width as usize, strip.size.height as usize);
                for py in sy..sy + sh {
                    let row = (py * 100 + sx) * 4..(py * 100 + sx + sw) * 4;
                    let painted = new.data()[row.clone()].to_vec();
                    shown.data_mut()[row].copy_from_slice(&painted);
                }
            }
            assert!(shown.data() == new.data(), "delta {delta:?}: the move and the strips give the frame");
        }
        let mut pm = numbered();
        let (strips, moved) = scroll_shift_region_moved(&mut pm, &clip, (12.0, 0.0), (12.0, 0.0), 1.0);
        assert_eq!(at(&pm, 20, 15), (32, 15), "the hand-computed pixel");
        assert_eq!(moved, Some(PresentMove { dst: (10, 10, 48, 40), dx: -12, dy: 0 }));
        assert_eq!(strips.len(), 1);
        assert_eq!((strips[0].origin.x, strips[0].size.width), (57.0, 13.0));
        // Nothing moved: no move.
        let mut still = numbered();
        assert_eq!(scroll_shift_region_moved(&mut still, &clip, (0.2, 0.0), (0.2, 0.0), 1.0).1, None);
        // A move larger than the clip: its strips are the clip, nothing was moved.
        let (whole, none) = scroll_shift_region_moved(&mut still, &clip, (80.0, 0.0), (80.0, 0.0), 1.0);
        assert_eq!((whole.len(), none), (1, None));
        assert_eq!(at(&still, 20, 15), (20, 15));
    }

    fn lr(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect {
            origin: LogicalPosition { x, y },
            size: LogicalSize { width: w, height: h },
        }
    }

    fn opaque(x: f32, y: f32, w: f32, h: f32, rgb: [u8; 3]) -> DisplayListItem {
        DisplayListItem::Rect {
            bounds: lr(x, y, w, h).into(),
            color: azul_css::props::basic::ColorU { r: rgb[0], g: rgb[1], b: rgb[2], a: 255 },
            border_radius: crate::solver3::display_list::BorderRadius::default(),
        }
    }

    /// A2-cpu-19 and A2-cpu-27: a view (20, 10) 200 x 100 over a two-coloured backdrop, its
    /// child one opaque ground inside a frame (key 7), and a `TextLayout` (it has bounds and
    /// paints nothing) over the view. A pan by 12 px:
    /// - with the frame at the identity the ground covers the view: the pixels move and the
    ///   damage is the strip alone (x 207 .. 220), not the box of the item that paints nothing;
    /// - with the frame scaled to a half the ground is painted on a quarter of the view: no
    ///   move, the view is repainted.
    /// Mutations: the item that paints nothing counted as an overlay adds two rects of the
    /// view's size; the fills taken where they are laid out move the pixels under the scale.
    #[test]
    fn a_views_pan_moves_pixels_only_under_a_ground_that_is_painted_there() {
        use std::sync::Arc;

        use azul_core::dom::DomId;
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let child = DisplayList {
            items: vec![
                DisplayListItem::PushReferenceFrame {
                    transform_key: azul_core::resources::TransformKey { id: 7 },
                    initial_transform: azul_core::transform::ComputedTransform3D { m: identity },
                    bounds: lr(0.0, 0.0, 400.0, 300.0).into(),
                },
                opaque(0.0, 0.0, 400.0, 300.0, [240, 240, 230]),
                DisplayListItem::PopReferenceFrame,
            ],
            ..Default::default()
        };
        let view = lr(20.0, 10.0, 200.0, 100.0);
        let host = DisplayList {
            items: vec![
                opaque(0.0, 0.0, 120.0, 200.0, [200, 0, 0]),
                opaque(120.0, 0.0, 200.0, 200.0, [0, 0, 200]),
                DisplayListItem::VirtualView {
                    child_dom_id: DomId { inner: 1 },
                    bounds: view.into(),
                    clip_rect: view.into(),
                    content_offset: LogicalPosition { x: -12.0, y: 0.0 },
                },
                DisplayListItem::TextLayout {
                    layout: Arc::new(()),
                    bounds: view.into(),
                    font_hash: crate::text3::cache::FontHash::from_hash(0),
                    font_size_px: 12.0,
                    color: azul_css::props::basic::ColorU { r: 0, g: 0, b: 0, a: 255 },
                },
            ],
            ..Default::default()
        };
        let views: std::collections::BTreeMap<DomId, Arc<DisplayList>> =
            [(DomId { inner: 1 }, Arc::new(child))].into_iter().collect();
        let shift = ViewShift { index: 2, clip: view, delta: (12.0, 0.0), offset: (12.0, 0.0) };
        let pan = |values: &HashMap<usize, azul_core::transform::ComputedTransform3D>| {
            let mut pm = AzulPixmap::new(300, 200).expect("a pixmap");
            execute_virtual_view_shift_with(&mut pm, &host, &views, &shift, 1.0, &ScrollOffsetMap::new(), values)
        };
        let moved = pan(&HashMap::new());
        assert_eq!(moved.moves, vec![PresentMove { dst: (20, 10, 188, 100), dx: -12, dy: 0 }]);
        assert_eq!(moved.damage.len(), 1, "the strip alone: {:?}", moved.damage);
        assert_eq!((moved.damage[0].origin.x, moved.damage[0].size.width), (207.0, 13.0));
        let mut half = identity;
        half[0][0] = 0.5;
        half[1][1] = 0.5;
        let scaled: HashMap<usize, azul_core::transform::ComputedTransform3D> =
            [(7, azul_core::transform::ComputedTransform3D { m: half })].into_iter().collect();
        let repainted = pan(&scaled);
        assert!(repainted.moves.is_empty(), "the ground is painted elsewhere: no move");
        assert_eq!(repainted.damage, vec![view], "the view is repainted");
    }

    /// A1-27: whether fills cover a rect is the answer the sampling gave, found with one test
    /// per fill when one fill covers it and with a row's own fills otherwise: one ground over
    /// the target; two halves that meet; two halves with a gap of 8 px (a sample falls in it);
    /// a gap of 2 px between samples (not seen, as before); a strip missing at the bottom.
    /// Mutation: the row's fills taken by x instead of by y calls the bottom strip covered.
    #[test]
    fn fills_cover_a_rect_as_the_samples_said() {
        let target = lr(20.0, 10.0, 200.0, 100.0);
        assert!(rect_covered_by(&target, &[lr(0.0, 0.0, 400.0, 300.0)]));
        assert!(rect_covered_by(&target, &[lr(0.0, 0.0, 120.0, 300.0), lr(120.0, 0.0, 280.0, 300.0)]));
        assert!(!rect_covered_by(&target, &[lr(0.0, 0.0, 120.0, 300.0), lr(128.0, 0.0, 280.0, 300.0)]));
        // Samples are at x = 22, 26, ..: a gap of 123 .. 125 lies between 122 and 126.
        assert!(rect_covered_by(&target, &[lr(0.0, 0.0, 123.0, 300.0), lr(125.0, 0.0, 280.0, 300.0)]));
        assert!(!rect_covered_by(&target, &[lr(0.0, 0.0, 400.0, 90.0)]), "rows 90 .. 110 are bare");
        assert!(!rect_covered_by(&target, &[]));
    }

    fn view_at(child: usize, r: LogicalRect, offset: (f32, f32)) -> DisplayListItem {
        DisplayListItem::VirtualView {
            child_dom_id: azul_core::dom::DomId { inner: child },
            bounds: r.into(),
            clip_rect: r.into(),
            content_offset: LogicalPosition { x: offset.0, y: offset.1 },
        }
    }

    fn listed(items: Vec<DisplayListItem>) -> DisplayList {
        DisplayList { items, ..Default::default() }
    }

    /// A1-31: the walks that look for views stop at the list's last view - and still reach
    /// it. A host of [fill, view, fill, fill]: the view is item 1 of 4.
    /// - Its child changed (a 10 x 10 fill at (5, 5) turned from red to blue): the damage is
    ///   that fill where the view shows it, (20 + 5, 10 + 5) 10 x 10.
    /// - Its content scrolled by 12 px: one shift, of item 1, by 12.
    /// - A host with no view at all: no damage, no shift.
    /// Mutation: `.take(last_view)` in place of `.take(last_view + 1)` in either walk stops
    /// before the view and finds nothing.
    #[test]
    fn the_walks_for_views_stop_at_the_last_view_and_reach_it() {
        use std::sync::Arc;

        use azul_core::dom::DomId;
        let view = lr(20.0, 10.0, 200.0, 100.0);
        let host = |offset: (f32, f32)| {
            listed(vec![
                opaque(0.0, 0.0, 300.0, 200.0, [9, 9, 9]),
                view_at(1, view, offset),
                opaque(250.0, 0.0, 10.0, 10.0, [1, 1, 1]),
                opaque(250.0, 20.0, 10.0, 10.0, [2, 2, 2]),
            ])
        };
        let child = |rgb: [u8; 3]| -> std::collections::BTreeMap<DomId, Arc<DisplayList>> {
            [(DomId { inner: 1 }, Arc::new(listed(vec![opaque(5.0, 5.0, 10.0, 10.0, rgb)])))].into_iter().collect()
        };
        let none = ScrollOffsetMap::new();
        let damage = compute_virtual_view_damage(&host((0.0, 0.0)), &child([0, 0, 255]), &child([255, 0, 0]), &none);
        assert!(!damage.is_empty(), "the view is the list's last view, and is looked at");
        let around = damage.iter().skip(1).fold(damage[0], |a, r| union_rect(&a, r));
        assert!(
            around.origin.x <= 25.0 && around.origin.y <= 15.0 && around.origin.x + around.size.width >= 35.0 && around.origin.y + around.size.height >= 25.0,
            "the changed fill, where the view shows it: {damage:?}"
        );
        assert!(around.size.width < 40.0 && around.size.height < 40.0, "and not the view: {damage:?}");

        let shifts = collect_virtual_view_shifts(&host((0.0, 0.0)), &host((-12.0, 0.0)), &none, &none);
        assert_eq!(shifts.len(), 1);
        assert_eq!((shifts[0].index, shifts[0].delta), (1, (12.0, 0.0)));
        // One list against itself, and lists with no view: nothing.
        let same = host((-12.0, 0.0));
        assert!(collect_virtual_view_shifts(&same, &same, &none, &none).is_empty());
        let plain = || listed(vec![opaque(0.0, 0.0, 300.0, 200.0, [9, 9, 9])]);
        assert!(collect_virtual_view_shifts(&plain(), &plain(), &none, &none).is_empty());
        assert!(compute_virtual_view_damage(&plain(), &child([0, 0, 255]), &child([255, 0, 0]), &none).is_empty());
    }

    /// A1-31: no scroll frame is shifted in a frame in which no offset moved, and the one
    /// whose offset moved still is. A scroll frame (id 4) with the clip (10, 10) 100 x 50:
    /// offsets (0, 0) -> (0, 0) give nothing; (0, 0) -> (0, 12) give that frame, by 12.
    /// Mutation: the early return taken whenever ANY offset is in the map (`any(|_| true)`
    /// negated) loses the shift.
    #[test]
    fn a_scroll_frame_is_shifted_only_in_a_frame_in_which_an_offset_moved() {
        let id: LocalScrollId = 4;
        let clip = lr(10.0, 10.0, 100.0, 50.0);
        let host = listed(vec![
            DisplayListItem::PushScrollFrame {
                clip_bounds: clip.into(),
                content_size: LogicalSize { width: 100.0, height: 500.0 },
                scroll_id: id,
            },
            opaque(10.0, 10.0, 100.0, 500.0, [9, 9, 9]),
            DisplayListItem::PopScrollFrame,
        ]);
        let at = |y: f32| -> ScrollOffsetMap { [(id, (0.0, y))].into_iter().collect() };
        let no_transforms = HashMap::new();
        assert!(collect_scroll_shifts(&host, &at(0.0), &at(0.0), &no_transforms, 1.0).is_empty());
        let moved = collect_scroll_shifts(&host, &at(12.0), &at(0.0), &no_transforms, 1.0);
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].0, moved[0].2), (id, (0.0, 12.0)));
    }

    /// A1-34: more damage rects than the merge can pair are gathered into a grid first. 2,000
    /// rects of 4 x 4 on a lattice of 40 px, 50 columns by 40 rows: none is within 8 px of
    /// another, so the pair rule alone merges nothing (two million tests a pass for 2,000
    /// rects out, each a pass of the painter). The box around them is 1964 x 1564, a cell of
    /// the 8 x 8 grid 245.5 x 195.5; every cell holds rects, whose boxes are 36 px or more
    /// apart (the lattice's gap), so 64 rects come out, and every rect put in lies inside one.
    /// 200 rects of the same lattice are under the bound and come out as they went in.
    /// Mutation: `MAX_COALESCE_RECTS` at `usize::MAX` leaves 2,000 rects.
    #[test]
    fn many_scattered_damage_rects_are_gathered_into_a_grid() {
        let lattice = |columns: usize, rows: usize| -> Vec<LogicalRect> {
            (0..rows).flat_map(|j| (0..columns).map(move |i| lr(40.0 * i as f32, 40.0 * j as f32, 4.0, 4.0))).collect()
        };
        let put_in = lattice(50, 40);
        let mut rects = put_in.clone();
        coalesce_damage_rects(&mut rects);
        assert_eq!(rects.len(), 64, "one rect per cell of the grid");
        for r in &put_in {
            assert!(
                rects.iter().any(|g| g.origin.x <= r.origin.x
                    && g.origin.y <= r.origin.y
                    && g.origin.x + g.size.width >= r.origin.x + r.size.width
                    && g.origin.y + g.size.height >= r.origin.y + r.size.height),
                "{r:?} is still damaged"
            );
        }
        let total: f32 = rects.iter().map(|g| g.size.width * g.size.height).sum();
        assert!(total < 1964.0 * 1564.0, "the cells' boxes, not the box around everything");
        let mut few = lattice(20, 10);
        coalesce_damage_rects(&mut few);
        assert_eq!(few, lattice(20, 10), "200 rects are under the bound: the pair rule alone");
    }

    /// A1-32: the keys whose value differs between two frames, found once per frame.
    /// - equal maps: none;
    /// - {1: 0.5, 2: 0.25} -> {1: 0.5, 2: 0.75}: key 2 (changed);
    /// - {1: 0.5} -> {1: 0.5, 4: 1.0}: key 4 (new; the counts differ);
    /// - {1: 0.5, 2: 0.25} -> {1: 0.5}: key 2 (gone; the counts differ);
    /// - {1: 0.5, 2: 0.25} -> {1: 0.5, 3: 0.25}: keys 2 and 3 - the SAME count, one gone and
    ///   one new: the old map is searched because a new key was not found in it.
    /// Mutation: the search of the old map only when the counts differ loses key 2 of the
    /// last case.
    #[test]
    fn the_keys_whose_value_changed_are_the_changed_the_new_and_the_gone() {
        let map = |pairs: &[(usize, f32)]| -> HashMap<usize, f32> { pairs.iter().copied().collect() };
        let changed = |old: &[(usize, f32)], new: &[(usize, f32)]| {
            let mut keys: Vec<usize> = changed_keys(&map(old), &map(new)).into_iter().collect();
            keys.sort_unstable();
            keys
        };
        assert!(changed(&[(1, 0.5), (2, 0.25)], &[(1, 0.5), (2, 0.25)]).is_empty());
        assert_eq!(changed(&[(1, 0.5), (2, 0.25)], &[(1, 0.5), (2, 0.75)]), vec![2]);
        assert_eq!(changed(&[(1, 0.5)], &[(1, 0.5), (4, 1.0)]), vec![4]);
        assert_eq!(changed(&[(1, 0.5), (2, 0.25)], &[(1, 0.5)]), vec![2]);
        assert_eq!(changed(&[(1, 0.5), (2, 0.25)], &[(1, 0.5), (3, 0.25)]), vec![2, 3]);
    }

    /// A1-36: what is painted over a view inside a reference frame is repainted where it is
    /// PAINTED when the view pans. A view (20, 10) 200 x 100 whose child is one opaque ground;
    /// after it a 20 x 10 panel laid out at (30, 20) inside a frame that moves it by (50, 0):
    /// it is painted at (80, 20). A pan by 12 px drags the pixels of x 80 .. 100 to 68 .. 88,
    /// so the damage must hold the panel where it is, (80, 20) 20 x 10, and where the move
    /// left it, (68, 20) 20 x 10.
    /// Mutation: the overlay placed by the scroll offsets alone (`moved_by(b, stack.scrolled())`)
    /// damages (30, 20) and (20, 20) instead, and neither rect reaches x = 88 .. 100.
    #[test]
    fn an_overlay_in_a_moved_frame_is_repainted_where_it_is_painted_when_the_view_pans() {
        use std::sync::Arc;

        use azul_core::dom::DomId;
        let moved_by_50 = azul_core::transform::ComputedTransform3D {
            m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [50.0, 0.0, 0.0, 1.0]],
        };
        let view = lr(20.0, 10.0, 200.0, 100.0);
        let host = listed(vec![
            view_at(1, view, (-12.0, 0.0)),
            DisplayListItem::PushReferenceFrame {
                transform_key: azul_core::resources::TransformKey { id: 9 },
                initial_transform: moved_by_50,
                bounds: lr(30.0, 20.0, 20.0, 10.0).into(),
            },
            opaque(30.0, 20.0, 20.0, 10.0, [0, 200, 0]),
            DisplayListItem::PopReferenceFrame,
        ]);
        let views: std::collections::BTreeMap<DomId, Arc<DisplayList>> =
            [(DomId { inner: 1 }, Arc::new(listed(vec![opaque(0.0, 0.0, 400.0, 300.0, [240, 240, 230])])))].into_iter().collect();
        let shift = ViewShift { index: 0, clip: view, delta: (12.0, 0.0), offset: (12.0, 0.0) };
        let mut pm = AzulPixmap::new(300, 200).expect("a pixmap");
        let out = execute_virtual_view_shift_with(&mut pm, &host, &views, &shift, 1.0, &ScrollOffsetMap::new(), &HashMap::new());
        assert_eq!(out.moves.len(), 1, "the ground covers the view: the pixels move");
        let holds = |x0: f32, x1: f32| {
            out.damage.iter().any(|r| r.origin.x <= x0 && r.origin.x + r.size.width >= x1 && r.origin.y <= 20.0 && r.origin.y + r.size.height >= 30.0)
        };
        assert!(holds(80.0, 100.0), "the panel where it is painted: {:?}", out.damage);
        assert!(holds(68.0, 88.0), "and where the move left its pixels: {:?}", out.damage);
    }

    /// A1-35: the coverage question at the PREVIOUS offset, asked with the fills of the new
    /// one. A view (20, 10) 200 x 100 over a two-coloured backdrop; its child's ground is laid
    /// out at (12, 0), 400 x 300. Panned from offset 0 to 12 (delta 12):
    /// - now the ground is painted from x = 12 + 20 - 12 = 20: the clip (20 .. 220) is covered;
    /// - before the pan it was painted from x = 12 + 20 - 0 = 32: the columns 20 .. 32 showed
    ///   the backdrop, and those pixels must not be moved. Asked with the new fills that is
    ///   the clip moved by the delta the other way, 8 .. 208, which the fill from 20 does not
    ///   cover: no move, the view is repainted.
    /// Mutation: the clip moved WITH the delta (`moved_by(shift.clip, (-delta.0, -delta.1))`,
    /// 32 .. 232) is covered, and the backdrop's pixels move.
    #[test]
    fn a_pan_asks_whether_the_content_covered_the_view_before_it_too() {
        use std::sync::Arc;

        use azul_core::dom::DomId;
        let view = lr(20.0, 10.0, 200.0, 100.0);
        let host = listed(vec![
            opaque(0.0, 0.0, 120.0, 200.0, [200, 0, 0]),
            opaque(120.0, 0.0, 200.0, 200.0, [0, 0, 200]),
            view_at(1, view, (-12.0, 0.0)),
        ]);
        let child = |x: f32| -> std::collections::BTreeMap<DomId, Arc<DisplayList>> {
            [(DomId { inner: 1 }, Arc::new(listed(vec![opaque(x, 0.0, 400.0, 300.0, [240, 240, 230])])))].into_iter().collect()
        };
        let shift = ViewShift { index: 2, clip: view, delta: (12.0, 0.0), offset: (12.0, 0.0) };
        let pan = |views: &std::collections::BTreeMap<DomId, Arc<DisplayList>>| {
            let mut pm = AzulPixmap::new(300, 200).expect("a pixmap");
            execute_virtual_view_shift_with(&mut pm, &host, views, &shift, 1.0, &ScrollOffsetMap::new(), &HashMap::new())
        };
        let uncovered_before = pan(&child(12.0));
        assert!(uncovered_before.moves.is_empty(), "the backdrop showed at x 20 .. 32 before the pan");
        assert_eq!(uncovered_before.damage, vec![view]);
        // Laid out at 0 it covered the view before (from x = 20) and covers it now (from 8).
        assert_eq!(pan(&child(0.0)).moves.len(), 1);
    }

    /// A1-37: a frame whose matrix changed with a new list is damaged by what it PAINTS, the
    /// frames inside it where their matrices put them. An outer frame (key 1), box (0, 0)
    /// 200 x 40, holds an inner frame (key 2) moved by (300, 0) with a 50 x 20 fill laid out
    /// at (20, 0): the fill is painted at x 320 .. 370. The new list bakes `translate(10, 0)`
    /// into the outer frame: the fill is now painted at 330 .. 380. The damage must hold the
    /// fill where it was and where it is, x 320 .. 380.
    /// Mutation: the extent of the items where they are laid out
    /// (`reference_frame_extent_walked`: (0, 0) 200 x 40) damages x 0 .. 210 and leaves the
    /// fill's old picture at 320 .. 370 on screen.
    #[test]
    fn a_frame_changed_by_a_new_list_is_damaged_where_the_frames_inside_it_paint() {
        let moved = |tx: f32| azul_core::transform::ComputedTransform3D {
            m: [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [tx, 0.0, 0.0, 1.0]],
        };
        let page = |outer: f32| {
            listed(vec![
                DisplayListItem::PushReferenceFrame {
                    transform_key: azul_core::resources::TransformKey { id: 1 },
                    initial_transform: moved(outer),
                    bounds: lr(0.0, 0.0, 200.0, 40.0).into(),
                },
                DisplayListItem::PushReferenceFrame {
                    transform_key: azul_core::resources::TransformKey { id: 2 },
                    initial_transform: moved(300.0),
                    bounds: lr(20.0, 0.0, 50.0, 20.0).into(),
                },
                opaque(20.0, 0.0, 50.0, 20.0, [0, 200, 0]),
                DisplayListItem::PopReferenceFrame,
                DisplayListItem::PopReferenceFrame,
            ])
        };
        let none = ScrollOffsetMap::new();
        let damage = compute_display_list_damage(&page(0.0), &page(10.0), &none, &none).expect("a paired diff");
        let holds = |x0: f32, x1: f32| {
            damage.iter().any(|r| r.origin.x <= x0 && r.origin.x + r.size.width >= x1 && r.origin.y <= 0.0 && r.origin.y + r.size.height >= 20.0)
        };
        assert!(holds(320.0, 370.0), "the fill where it was painted: {damage:?}");
        assert!(holds(330.0, 380.0), "and where it is painted now: {damage:?}");
    }

    /// A1-38: a filter the flat walk does not apply gets a layer whatever it is, not only a
    /// blur. A 100 x 100 frame, a red 40 x 40 fill at (10, 10) inside `filter:
    /// grayscale(100%)`: painted through the layers it is grey - 0.2126 * 255 = 54 in every
    /// channel - and the page next to it is the white the frame was cleared to.
    /// Mutation: a layer for a blur alone (`has_blur` in `allocate_layers_from_display_list`)
    /// allocates none, and the fill comes out red.
    #[test]
    fn a_filter_without_a_blur_gets_a_layer_and_is_applied() {
        use azul_css::props::basic::length::PercentageValue;
        let dl = listed(vec![
            DisplayListItem::PushFilter {
                bounds: lr(10.0, 10.0, 40.0, 40.0).into(),
                filters: vec![StyleFilter::Grayscale(PercentageValue::new(100.0))],
            },
            opaque(10.0, 10.0, 40.0, 40.0, [255, 0, 0]),
            DisplayListItem::PopFilter,
        ]);
        let mut comp = CompositorState::new(100, 100);
        comp.allocate_layers_from_display_list(&dl, 1.0, &HashMap::new(), &HashMap::new());
        assert!(comp.layers.values().any(|l| !l.filters.is_empty() && !l.is_backdrop_filter), "a layer for the group");
        let rr = RendererResources::default();
        let fm = FontManager::new(rust_fontconfig::FcFontCache::default()).expect("a font manager");
        let mut gc = GlyphCache::new();
        comp.render_layers(&dl, 1.0, &rr, &fm, &mut gc, &CpuRenderState::new(ScrollOffsetMap::new())).unwrap();
        let mut out = AzulPixmap::new(100, 100).expect("a pixmap");
        out.fill(255, 255, 255, 255);
        comp.composite_frame(&mut out, 1.0);
        let (r, g, b) = {
            let i = ((30 * 100 + 30) * 4) as usize;
            (out.data()[i], out.data()[i + 1], out.data()[i + 2])
        };
        assert!(r == g && g == b && (53..=55).contains(&r), "grey of red, 54: got ({r}, {g}, {b})");
    }

    /// A1-42: a `PopBackdropFilter` closes the layer its own push opened, and no other. An
    /// outer backdrop filter (a layer) holds an inner one with no filters (no layer) and,
    /// after it, a filter group (a layer): that group's layer is the OUTER backdrop layer's
    /// child.
    /// Mutation: the pop paired by "is the top layer a backdrop layer" closes the outer layer
    /// at the inner pop; the filter group's layer becomes the root's child and the outer
    /// layer, which does not skip its range, paints the group a second time.
    #[test]
    fn a_backdrop_filters_pop_closes_the_layer_its_own_push_opened() {
        use azul_css::props::basic::length::PercentageValue;
        let invert = || vec![StyleFilter::Invert(PercentageValue::new(100.0))];
        let dl = listed(vec![
            opaque(0.0, 0.0, 100.0, 100.0, [0, 0, 255]),
            DisplayListItem::PushBackdropFilter { bounds: lr(0.0, 0.0, 100.0, 100.0).into(), filters: invert() },
            DisplayListItem::PushBackdropFilter { bounds: lr(0.0, 0.0, 50.0, 50.0).into(), filters: Vec::new() },
            DisplayListItem::PopBackdropFilter,
            DisplayListItem::PushFilter { bounds: lr(60.0, 60.0, 20.0, 20.0).into(), filters: invert() },
            opaque(60.0, 60.0, 20.0, 20.0, [255, 0, 0]),
            DisplayListItem::PopFilter,
            DisplayListItem::PopBackdropFilter,
        ]);
        let mut comp = CompositorState::new(100, 100);
        comp.allocate_layers_from_display_list(&dl, 1.0, &HashMap::new(), &HashMap::new());
        let backdrop = comp.layers.values().find(|l| l.is_backdrop_filter).expect("the outer backdrop layer");
        assert_eq!(backdrop.children.len(), 1, "the filter group inside it is its child");
        let child = comp.layers.get(&backdrop.children[0]).expect("the child layer");
        assert_eq!(child.display_list_range, (5, 6), "the filter group's own range");
    }

    /// A1-39: a layer's walk steps over the ranges of its child layers, however many, and
    /// paints every other item. Six 10 x 10 fills side by side (item `k` at x = 10 k, red
    /// 40 k); the ranges (1, 2) and (4, 6) belong to child layers: the items 0, 2 and 3 are
    /// painted, 1, 4 and 5 are not (the pixmap keeps its white there).
    /// Mutation: the cursor not advanced past a range that ended (`e <= i` as `e < i`) is
    /// harmless here; `i = e + 1` after a range drops item 2; the ranges unsorted and the
    /// cursor on the second one first paints item 1.
    #[test]
    fn a_layers_walk_steps_over_its_child_layers_ranges() {
        let dl = listed((0..6u8).map(|k| opaque(10.0 * f32::from(k), 0.0, 10.0, 10.0, [40 * k, 0, 0])).collect());
        let fm = FontManager::new(rust_fontconfig::FcFontCache::default()).expect("a font manager");
        let mut gc = GlyphCache::new();
        let mut pm = AzulPixmap::new(60, 10).expect("a pixmap");
        pm.fill(255, 255, 255, 255);
        render_display_list_range(
            &dl,
            &mut pm,
            0,
            6,
            &[(4, 6), (1, 2)],
            0.0,
            0.0,
            1.0,
            &RendererResources::default(),
            &fm,
            &mut gc,
            &CpuRenderState::new(ScrollOffsetMap::new()),
            false,
        )
        .unwrap();
        let red_at = |k: u32| pm.data()[((5 * 60 + 10 * k + 5) * 4) as usize];
        let green_at = |k: u32| pm.data()[((5 * 60 + 10 * k + 5) * 4 + 1) as usize];
        for k in [0u32, 2, 3] {
            assert_eq!((red_at(k), green_at(k)), ((40 * k) as u8, 0), "item {k} is this layer's and is painted");
        }
        for k in [1u32, 4, 5] {
            assert_eq!((red_at(k), green_at(k)), (255, 255), "item {k} is a child layer's and is stepped over");
        }
    }

    /// A1-40: the root layer is the frame - copied, not blended over what the frame was
    /// cleared to. A translucent window: clear colour (0, 0, 255, 128), a red 10 x 10 fill at
    /// (0, 0). Outside the fill the frame holds the clear colour exactly; blended onto the
    /// frame the backend cleared to the same colour, its alpha came out 128 + 128 * 127 / 255
    /// = 191.
    /// Mutation: `blit_pixmap(&layer.pixbuf, output, 0, 0, 1.0)` for the root gives 191.
    #[test]
    fn the_root_layer_is_copied_into_the_frame() {
        let dl = listed(vec![opaque(0.0, 0.0, 10.0, 10.0, [255, 0, 0])]);
        let clear = [0u8, 0, 255, 128];
        let mut comp = CompositorState::new(40, 20);
        comp.set_clear_color(clear);
        comp.allocate_layers_from_display_list(&dl, 1.0, &HashMap::new(), &HashMap::new());
        let fm = FontManager::new(rust_fontconfig::FcFontCache::default()).expect("a font manager");
        let mut gc = GlyphCache::new();
        comp.render_layers(&dl, 1.0, &RendererResources::default(), &fm, &mut gc, &CpuRenderState::new(ScrollOffsetMap::new())).unwrap();
        let mut out = AzulPixmap::new(40, 20).expect("a pixmap");
        out.fill(clear[0], clear[1], clear[2], clear[3]);
        comp.composite_frame(&mut out, 1.0);
        let at = |x: u32, y: u32| {
            let i = ((y * 40 + x) * 4) as usize;
            [out.data()[i], out.data()[i + 1], out.data()[i + 2], out.data()[i + 3]]
        };
        assert_eq!(at(30, 10), clear, "the cleared frame, once");
        assert_eq!(at(5, 5), [255, 0, 0, 255], "the fill");
    }

    /// A1-44: what is painted over movers, read from the list once for all of them, is what
    /// the per-mover reading found. A list of [mover A's fill, mover B's fill, a ring over
    /// both, a scrollbar-less tail fill inside B]: destinations A = (0, 0) 100 x 20 and
    /// B = (0, 30) 100 x 20.
    /// - Over A: the items after A's first item (index 0) that lie inside no destination -
    ///   the ring (index 2), not B's fill (inside B), not the tail (inside B).
    /// - Over B: the items after B's first item (index 1): the ring again.
    /// - A destination that holds no item (`first` is none): nothing.
    /// Mutation: `*i >= f` in `over` returns a mover's own first item when it lies inside no
    /// destination (here it lies inside one, so the mutation that drops the `first` test
    /// altogether is the one this fails: the empty destination then gets the ring).
    #[test]
    fn what_is_painted_over_movers_is_read_once_and_found_per_mover() {
        let (a, b) = (lr(0.0, 0.0, 100.0, 20.0), lr(0.0, 30.0, 100.0, 20.0));
        let ring = lr(-2.0, -2.0, 104.0, 54.0);
        let dl = listed(vec![
            opaque(0.0, 0.0, 100.0, 20.0, [1, 1, 1]),
            opaque(0.0, 30.0, 100.0, 20.0, [2, 2, 2]),
            opaque(ring.origin.x, ring.origin.y, ring.size.width, ring.size.height, [3, 3, 3]),
            opaque(10.0, 35.0, 20.0, 10.0, [4, 4, 4]),
        ]);
        let destinations = [a, b];
        let once = PaintedOverMovers::of(&dl, &destinations);
        assert_eq!(once.candidates.len(), 1, "the ring alone lies inside no destination");
        assert_eq!(once.over(&dl, &a), vec![ring]);
        assert_eq!(once.over(&dl, &b), vec![ring]);
        assert_eq!(once.over(&dl, &a), painted_over_mover(&dl, &a, &destinations));
        let nowhere = lr(500.0, 500.0, 10.0, 10.0);
        assert!(once.over(&dl, &nowhere).is_empty(), "no item of the list is inside it");
    }

    /// A1-45: the clip of a shifting scroll frame is where the frames around it PAINT. An
    /// outer frame (id 1) whose offset went from 0 to 0.3 px - under half a device pixel, so
    /// it is not shifted and stays painted at 0 - around an inner frame (id 2) with the clip
    /// (10, 50) 100 x 40, scrolled from 0 to 12. The inner frame's pixels are at y = 50 on
    /// screen (the outer one did not move), and that is the clip to move; with the real
    /// offsets it came out at 49.7.
    /// Mutation: the walk's stack on `scroll_offsets` gives 49.7.
    #[test]
    fn a_shifting_frames_clip_is_where_the_frames_around_it_paint() {
        let frame = |id: LocalScrollId, clip: LogicalRect| DisplayListItem::PushScrollFrame {
            clip_bounds: clip.into(),
            content_size: LogicalSize { width: 200.0, height: 2000.0 },
            scroll_id: id,
        };
        let host = listed(vec![
            frame(1, lr(0.0, 0.0, 200.0, 200.0)),
            frame(2, lr(10.0, 50.0, 100.0, 40.0)),
            opaque(10.0, 50.0, 100.0, 500.0, [9, 9, 9]),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::PopScrollFrame,
        ]);
        let before: ScrollOffsetMap = [(1, (0.0, 0.0)), (2, (0.0, 0.0))].into_iter().collect();
        let now: ScrollOffsetMap = [(1, (0.0, 0.3)), (2, (0.0, 12.0))].into_iter().collect();
        let shifts = collect_scroll_shifts(&host, &now, &before, &HashMap::new(), 1.0);
        assert_eq!(shifts.len(), 1, "the inner frame alone shifts: {shifts:?}");
        assert_eq!((shifts[0].0, shifts[0].2), (2, (0.0, 12.0)));
        assert_eq!((shifts[0].1.origin.x, shifts[0].1.origin.y), (10.0, 50.0), "where its pixels are");
    }

    /// A1-48: a fill inside a clip nested in the scrolling frame covers what the clip lets
    /// show, not its whole bounds. A scroll frame (id 4) with the clip (0, 0) 100 x 300 over a
    /// two-coloured backdrop; its content is one opaque ground, 100 x 2000. Scrolled from 0 to
    /// 12:
    /// - the ground directly in the frame covers the clip at both offsets: the pixels move;
    /// - the same ground inside a clip (0, 0) 100 x 100 of the content shows in the rows
    ///   -12 .. 88 only; below it the backdrop shows, and moving the clip's pixels would drag
    ///   it: not eligible.
    /// Mutation: the fill counted with its full bounds makes the clipped one eligible.
    #[test]
    fn a_fill_inside_a_nested_clip_covers_only_what_the_clip_shows() {
        let clip = lr(0.0, 0.0, 100.0, 300.0);
        let page = |nested: bool| {
            let mut items = vec![
                opaque(0.0, 0.0, 50.0, 300.0, [200, 0, 0]),
                opaque(50.0, 0.0, 50.0, 300.0, [0, 0, 200]),
                DisplayListItem::PushScrollFrame {
                    clip_bounds: clip.into(),
                    content_size: LogicalSize { width: 100.0, height: 2000.0 },
                    scroll_id: 4,
                },
            ];
            if nested {
                items.push(DisplayListItem::PushClip {
                    bounds: lr(0.0, 0.0, 100.0, 100.0).into(),
                    border_radius: crate::solver3::display_list::BorderRadius::default(),
                });
            }
            items.push(opaque(0.0, 0.0, 100.0, 2000.0, [240, 240, 230]));
            if nested {
                items.push(DisplayListItem::PopClip);
            }
            items.push(DisplayListItem::PopScrollFrame);
            listed(items)
        };
        let now: ScrollOffsetMap = [(4, (0.0, 12.0))].into_iter().collect();
        let eligible = |list: &DisplayList| scroll_fast_path_eligible_in(list, 4, &clip, (0.0, 12.0), (0.0, 0.0), &now, &HashMap::new());
        assert!(eligible(&page(false)), "the ground covers the frame at both offsets");
        assert!(!eligible(&page(true)), "inside a 100 px clip it covers a third of it");
    }

    /// A2-cpu-06: a pixel move takes the columns a paint under the clip may write, and no
    /// other. A clip (20, 10) 40.5 x 30 ends between the pixels 60 and 61: fills under it stop
    /// at column 59. A pan by 4 moves the columns 24 .. 59 to 20 .. 55; column 56 keeps its
    /// pixel (it is in the strip that is repainted) and column 60, the neighbour's, is not
    /// read.
    /// Mutation: the far edge by `ceil` (61) moves the neighbour's column 60 into column 56.
    #[test]
    fn a_pixel_move_stops_where_the_fills_under_the_clip_stop() {
        let mut pm = numbered();
        let clip = lr(20.0, 10.0, 40.5, 30.0);
        let (_, moved) = scroll_shift_region_moved(&mut pm, &clip, (4.0, 0.0), (4.0, 0.0), 1.0);
        assert_eq!(moved, Some(PresentMove { dst: (20, 10, 36, 30), dx: -4, dy: 0 }));
        assert_eq!(at(&pm, 55, 15), (59, 15), "the last column that is the clip's");
        assert_eq!(at(&pm, 56, 15), (56, 15), "not the neighbour's column 60");
        assert_eq!(at(&pm, 60, 15), (60, 15));
    }


    /// A1-61: the overlay scan of a scroll step reads the bounds of the items that can be
    /// overlays - those painted after the frame - and not of every item of the list. A page
    /// of n rows inside the frame and two boxes after it (one over the frame's clip, one
    /// beside it): two bounds are read whether n is 50 or 200, and the overlay found is the
    /// part of the first box inside the clip. (Every item's bounds were read before the test
    /// that skips it: n + 2 reads.)
    /// Mutation: the bounds read before `can_be_one` counts 52 and 202.
    #[test]
    fn the_overlay_scan_reads_the_bounds_of_what_is_painted_after_the_frame() {
        let clip = lr(0.0, 0.0, 100.0, 300.0);
        let page = |rows: usize| {
            let mut items = vec![DisplayListItem::PushScrollFrame {
                clip_bounds: clip.into(),
                content_size: LogicalSize { width: 100.0, height: 2000.0 },
                scroll_id: 4,
            }];
            for row in 0..rows {
                items.push(opaque(0.0, row as f32 * 10.0, 100.0, 10.0, [240, 240, 230]));
            }
            items.push(DisplayListItem::PopScrollFrame);
            items.push(opaque(80.0, 20.0, 40.0, 30.0, [0, 0, 200]));
            items.push(opaque(150.0, 20.0, 40.0, 30.0, [0, 200, 0]));
            listed(items)
        };
        let scan = |rows: usize| {
            let list = page(rows);
            let &(_, end) = frame_pushes(&list, 4).first().expect("the scroll frame");
            overlay_rects_after_counted(&list, 4, end, &clip, &ScrollOffsetMap::new(), &HashMap::new())
        };
        let (small, read_small) = scan(50);
        let (large, read_large) = scan(200);
        assert_eq!((read_small, read_large), (2, 2), "the two boxes after the frame, however long the page");
        assert_eq!(small, vec![lr(80.0, 20.0, 20.0, 30.0)], "the box over the clip, cut to it");
        assert_eq!(small, large);
    }

    /// A3-core-26 (b): the scans of the shifts ask the LIST where a run paints, not the item.
    /// A run painted after a scroll frame, beside the frame's clip (x 0 .. 100): two glyphs
    /// at 20 px, pens at x = 150 and 162. The item's estimate begins an em left of the first
    /// pen, at x = 130: beside the clip. Its ink begins at x = 89 (a mark that reaches 2.9 em
    /// LEFT of its pen: 150 - 58, less the pad of 3): over the clip. What a scroll step has
    /// to repaint after its move is the part of the ink over the clip, (89, 33) 11 x 24 -
    /// the move drags those pixels - and what is painted over a mover (`PaintedOverMovers`)
    /// counts the run by its ink too: with a mover that lands on (120, 20) 70 x 50 the
    /// estimate lies inside the landing box (the run is no candidate) and the ink does not.
    /// Mutation: `it.visual_bounds()` at either site, as it was: nothing to repaint, no
    /// candidate.
    #[test]
    fn the_scans_of_a_shift_take_a_run_by_the_ink_its_list_knows() {
        let clip = lr(0.0, 0.0, 100.0, 300.0);
        let everything = lr(0.0, 0.0, 1000.0, 1000.0);
        let pen = |x: f32| azul_core::ui_solver::GlyphInstance {
            index: 1,
            point: LogicalPosition { x, y: 50.0 },
            size: LogicalSize { width: 0.0, height: 20.0 },
        };
        let mut page = listed(vec![
            DisplayListItem::PushScrollFrame {
                clip_bounds: clip.into(),
                content_size: LogicalSize { width: 100.0, height: 2000.0 },
                scroll_id: 4,
            },
            opaque(0.0, 0.0, 100.0, 2000.0, [240, 240, 230]),
            DisplayListItem::PopScrollFrame,
            DisplayListItem::Text {
                glyphs: vec![pen(150.0), pen(162.0)],
                font_hash: crate::text3::cache::FontHash::from_hash(1),
                font_size_px: 20.0,
                color: ColorU { r: 0, g: 0, b: 0, a: 255 },
                clip_rect: everything.into(),
                line_box: everything.into(),
                source_node_index: None,
            },
        ]);
        let estimate = page.items[3].visual_bounds().expect("a run has bounds");
        assert_eq!(estimate.origin.x, 130.0, "premise: an em left of the first pen, beside the clip");
        let scan = |page: &DisplayList| overlay_rects_after_frame_in(page, 4, &clip, &ScrollOffsetMap::new(), &HashMap::new());
        let landing = [lr(120.0, 20.0, 70.0, 50.0)];
        let over_movers =
            |page: &DisplayList| PaintedOverMovers::of(page, &landing).candidates.iter().any(|(index, _, _)| *index == 3);
        assert!(scan(&page).is_empty(), "premise: by its estimate the run is beside the clip");
        assert!(!over_movers(&page), "premise: by its estimate the run lies in the landing box");
        // The ink: from 61 px left of the first pen to 26 px right of it, 17 px above to 7 below.
        page.text_ink = vec![
            None,
            None,
            None,
            Some(crate::solver3::display_list::TextInk { min: (-61.0, -17.0), max: (26.0, 7.0), glyphs: 2 }),
        ];
        assert_eq!(page.visual_bounds_of(3), Some(lr(89.0, 33.0, 87.0, 24.0)));
        assert_eq!(scan(&page), vec![lr(89.0, 33.0, 11.0, 24.0)], "the part of the ink over the clip");
        assert!(over_movers(&page), "the ink reaches out of the landing box");
    }
}

#[cfg(test)]
mod audit_a1_composite_reach_tests {
    use super::*;

    fn matrix(m: [[f32; 4]; 4]) -> azul_core::transform::ComputedTransform3D {
        azul_core::transform::ComputedTransform3D { m }
    }

    fn rect(x: f32, y: f32, w: f32, h: f32) -> LogicalRect {
        LogicalRect::new(LogicalPosition::new(x, y), LogicalSize::new(w, h))
    }

    /// A1-64: where a rect inside a frame is painted. Through a move: its image. Through a
    /// frame that is composited (a scale, a turn): its image grown by what the resampling
    /// reaches, 2 px in the frame's own space on every side, and a pixel where it lands.
    /// Hand-computed for (10, 10) 20 x 10 about the origin (0, 0):
    /// - `translate(5, 7)`: (15, 17) 20 x 10;
    /// - `scale(3)`: the corners (8, 8) .. (32, 22) land at (24, 24) .. (96, 66), a pixel
    ///   more: (23, 23) 74 x 44 (the image alone: (30, 30) 60 x 30);
    /// - `translate(5, 7)` inside `scale(3)`: (13, 15) .. (37, 29) land at (39, 45) ..
    ///   (111, 87): (38, 44) 74 x 44;
    /// - a quarter turn (x' = -y, y' = x): x 8 .. 32, y 8 .. 22 land at x -22 .. -8,
    ///   y 8 .. 32: (-23, 7) 16 x 26.
    /// Mutation: the image alone (as it was) leaves the ring a composite paints out of the
    /// damage: a box turned by 30 degrees whose tip is at x = 65.0 keeps a faint column 64
    /// when a value turns it elsewhere (`a2_cpu_the_damaged_render_is_the_full_render_over_
    /// random_pans_zooms_fades_and_edits`, seed 1, step 19: the pixel (64, 138)).
    #[test]
    fn what_a_composited_frame_paints_reaches_past_the_image_of_its_content() {
        let r = rect(10.0, 10.0, 20.0, 10.0);
        let origin = LogicalPosition::new(0.0, 0.0);
        let by = |tx: f32, ty: f32, k: f32| {
            matrix([[k, 0.0, 0.0, 0.0], [0.0, k, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [tx, ty, 0.0, 1.0]])
        };
        assert_eq!(FrameStack::default().map(r), Some(r), "no frame: the rect");
        let mut moved = FrameStack::default();
        moved.push(origin, by(5.0, 7.0, 1.0));
        assert_eq!(moved.map(r), Some(rect(15.0, 17.0, 20.0, 10.0)), "a move paints the image");
        let mut scaled = FrameStack::default();
        scaled.push(origin, by(0.0, 0.0, 3.0));
        assert_eq!(scaled.map(r), Some(rect(23.0, 23.0, 74.0, 44.0)), "a scaled frame is composited");
        scaled.push(origin, by(5.0, 7.0, 1.0));
        assert_eq!(scaled.map(r), Some(rect(38.0, 44.0, 74.0, 44.0)), "a move inside it");
        let mut turned = FrameStack::default();
        turned.push(
            origin,
            matrix([[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]]),
        );
        assert_eq!(turned.map(r), Some(rect(-23.0, 7.0, 16.0, 26.0)), "a quarter turn");
    }
}

#[cfg(test)]
#[path = "compositor_test.rs"]
mod compositor_test;
