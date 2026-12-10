//! GPU value caching for CSS transforms, opacity, background colors, and scrollbar fades.
//!
//! Synchronizes `StyledDom` property changes into [`GpuValueCache`] stamped maps, emits
//! minimal delta events ([`GpuEventChanges`]), and tracks write generations for renderers.

#[cfg(not(feature = "std"))]
use alloc::collections::BTreeMap as HashMap;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
#[cfg(feature = "std")]
use std::collections::HashMap;

use azul_css::props::style::StyleTransformOrigin;

use crate::{
    dom::{DomId, NodeId, ScrollbarOrientation},
    resources::{ColorKey, OpacityKey, TransformKey},
    styled_dom::StyledDom,
    transform::{detect_cpu_features, ComputedTransform3D, RotationMode},
    work_count::WorkCount,
};

/// A map of this module keyed by a node (a `HashMap`, or a `BTreeMap` in a
/// build without `std`).
pub type NodeMap<V> = HashMap<NodeId, V>;
/// A map of this module keyed by a DOM and one of its nodes.
pub type DomNodeMap<V> = HashMap<(DomId, NodeId), V>;

/// The transform channels of a [`GpuValueCache`]: each is a map of keys and
/// a map of values by node.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum TransformChannel {
    /// The thumb of a scroll container's vertical scrollbar.
    ScrollbarVertical,
    /// The thumb of a scroll container's horizontal scrollbar.
    ScrollbarHorizontal,
    /// The node's CSS `transform` (owned by [`GpuValueCache::synchronize`]).
    Css,
    /// Engine-driven movement of the painted node (layout slide, enter track, or drag).
    Animation,
    /// How far a scroll moved a `position: sticky` box since its layout.
    Sticky,
    /// The highlight of a material's sheen layer, moved to the cursor.
    Sheen,
}

/// The opacity channels of a [`GpuValueCache`] that are keyed by a node (a
/// scrollbar's fade is keyed by its DOM and node: `set_scrollbar_opacity`).
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum OpacityChannel {
    /// The node's CSS `opacity` (owned by [`GpuValueCache::synchronize`]).
    Css,
    /// Engine-driven opacity transition (enter, exit, or layout slide fade).
    Animation,
    /// The eased strength of a material's sheen layer.
    Sheen,
}

/// What rewrites the node ids of a [`GpuValueCache`]'s maps after a DOM
/// rebuild ([`GpuValueCache::rekey_nodes`]): called once per map.
pub trait RekeyNodes {
    /// Rewrites the keys of a map keyed by a node.
    fn node_map<V>(&mut self, map: &mut NodeMap<V>);
    /// Rewrites the keys of a map keyed by a DOM and a node.
    fn dom_node_map<V>(&mut self, map: &mut DomNodeMap<V>);
}

/// Key trait required by [`StampedMap`] (`Eq + Hash` with `std`, `Ord` without `std`).
#[cfg(feature = "std")]
pub trait StampedKey: Eq + core::hash::Hash {}
#[cfg(feature = "std")]
impl<K: Eq + core::hash::Hash> StampedKey for K {}
/// What the key of a [`StampedMap`] has to be: what the map of this build
/// asks of a key (`Eq + Hash` for the `HashMap` of a build with `std`, `Ord`
/// for the `BTreeMap` of one without). Every such type is one.
#[cfg(not(feature = "std"))]
pub trait StampedKey: Ord {}
#[cfg(not(feature = "std"))]
impl<K: Ord> StampedKey for K {}

/// Write-stamped map storing keys or values for one [`GpuValueCache`] channel.
///
/// Tracks a process-wide monotonic write stamp so readers ([`GpuValueCache::value_generation`]
/// and [`GpuValueCache::transform_stamps`]) can skip work when equal stamps match:
///
/// - `0` represents an unwritten empty map; clones preserve the source map's stamp.
/// - [`Self::insert`], [`Self::remove`], and [`Self::retain`] advance the stamp only when
///   entries actually change; `DerefMut` (`entry`, `clear`, etc.) always advances the stamp,
///   so per-frame paths should use the three typed methods.
/// - Replacing a map whole (with an empty map or earlier clone) restores that source's older
///   stamp, so readers must compare stamps for equality rather than taking a maximum.
#[derive(Clone)]
pub struct StampedMap<V, K = NodeId> {
    map: HashMap<K, V>,
    stamp: u64,
}

/// A stamp no [`StampedMap`] has had before.
fn next_map_stamp() -> u64 {
    // Process-wide: two maps with the same stamp must have the same content, and readers compare the
    // stamps of maps of different caches (a clone keeps the stamp of what it copies), so a number
    // may be handed out only once in the whole process.
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, AtomicOrdering::Relaxed) as u64
}

impl<V, K> Default for StampedMap<V, K> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            stamp: 0,
        }
    }
}

impl<V: core::fmt::Debug, K: core::fmt::Debug> core::fmt::Debug for StampedMap<V, K> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&self.map, f)
    }
}

/// Equal content; the stamps are not compared (two maps filled alike by
/// different writes are equal).
impl<V: PartialEq, K: StampedKey> PartialEq for StampedMap<V, K> {
    fn eq(&self, other: &Self) -> bool {
        self.map == other.map
    }
}

impl<V, K> core::ops::Deref for StampedMap<V, K> {
    type Target = HashMap<K, V>;

    fn deref(&self) -> &Self::Target {
        &self.map
    }
}

impl<V, K> core::ops::DerefMut for StampedMap<V, K> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.stamp = next_map_stamp();
        &mut self.map
    }
}

impl<'a, V, K> IntoIterator for &'a StampedMap<V, K> {
    type Item = (&'a K, &'a V);
    type IntoIter = <&'a HashMap<K, V> as IntoIterator>::IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        self.map.iter()
    }
}

impl<V, K> StampedMap<V, K> {
    /// The stamp of the content: equal stamps, equal content.
    #[must_use]
    pub const fn stamp(&self) -> u64 {
        self.stamp
    }
}

impl<V, K: StampedKey> StampedMap<V, K> {
    /// `HashMap::remove`; a new stamp when the key had an entry.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        let removed = self.map.remove(key);
        if removed.is_some() {
            self.stamp = next_map_stamp();
        }
        removed
    }

    /// `HashMap::retain` for a test that only reads the value; a new stamp
    /// when an entry was dropped.
    pub fn retain<F: FnMut(&K, &V) -> bool>(&mut self, mut keep: F) {
        let before = self.map.len();
        self.map.retain(|key, value| keep(key, value));
        if self.map.len() != before {
            self.stamp = next_map_stamp();
        }
    }
}

impl<V: PartialEq, K: StampedKey> StampedMap<V, K> {
    /// `HashMap::insert`; a new stamp unless the key already had this
    /// value.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        if self.map.get(&key) != Some(&value) {
            self.stamp = next_map_stamp();
        }
        self.map.insert(key, value)
    }
}

/// Single write-stamped value inside [`GpuValueCache`] (such as sheen lighting).
///
/// Read via `Deref` and written via [`Self::set`], advancing its stamp only when the value
/// changes.
#[derive(Clone, Default)]
pub struct StampedValue<T> {
    value: T,
    stamp: u64,
}

impl<T: core::fmt::Debug> core::fmt::Debug for StampedValue<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&self.value, f)
    }
}

impl<T> core::ops::Deref for StampedValue<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

/// Compared with a plain value: `cache.sheen_light == light`.
impl<T: PartialEq> PartialEq<T> for StampedValue<T> {
    fn eq(&self, other: &T) -> bool {
        self.value == *other
    }
}

impl<T> StampedValue<T> {
    /// The stamp of the value: equal stamps, equal value. 0 is the default
    /// nobody wrote.
    #[must_use]
    pub const fn stamp(&self) -> u64 {
        self.stamp
    }
}

impl<T: PartialEq> StampedValue<T> {
    /// Writes `value`; a new stamp when it is another one. Returns whether
    /// it is.
    pub fn set(&mut self, value: T) -> bool {
        let changed = self.value != value;
        if changed {
            self.stamp = next_map_stamp();
        }
        self.value = value;
        changed
    }
}

/// Caches `WebRender` transform, opacity, and color keys along with their current values for
/// DOM nodes, generating minimal delta events when synchronized with `StyledDom`.
#[derive(Default, Debug, Clone)]
pub struct GpuValueCache {
    /// Vertical scrollbar thumb transform keys (keyed by scrollable node ID)
    pub transform_keys: StampedMap<TransformKey>,
    /// Current vertical scrollbar thumb transform values
    pub current_transform_values: StampedMap<ComputedTransform3D>,
    /// Horizontal scrollbar thumb transform keys (keyed by scrollable node ID)
    pub h_transform_keys: StampedMap<TransformKey>,
    /// Current horizontal scrollbar thumb transform values
    pub h_current_transform_values: StampedMap<ComputedTransform3D>,
    /// CSS `transform` keys (keyed by node ID), kept separate from scrollbar keys to avoid
    /// `SpatialTreeItemKey` collisions.
    pub css_transform_keys: StampedMap<TransformKey>,
    /// Current CSS transform values (keyed by node ID)
    pub css_current_transform_values: StampedMap<ComputedTransform3D>,
    /// Border-box size (logical px) each [`Self::css_current_transform_values`] matrix was
    /// resolved against for `transform-origin` and `translate()` percentages.
    ///
    /// Populated by cascade resolution so [`Self::reference_frame_at`] and
    /// [`Self::refresh_transform_values`] reuse the cached matrix when the node size matches;
    /// external event writes drop the size entry so the next pass re-resolves from the cascade.
    css_transform_sizes: HashMap<NodeId, (f32, f32)>,
    /// Animation transform keys (keyed by node ID).
    ///
    /// Separate from `css_transform_keys` because `synchronize` owns that map and evicts entries
    /// not backed by a CSS `transform` property.
    pub anim_transform_keys: StampedMap<TransformKey>,
    /// Current animation transform values (keyed by node ID).
    pub anim_current_transform_values: StampedMap<ComputedTransform3D>,
    /// Sticky transform keys (keyed by node ID) for `position: sticky` boxes, allocated by
    /// `synchronize` in a separate channel from `css_transform_keys`.
    pub sticky_transform_keys: StampedMap<TransformKey>,
    /// Current sticky scroll offsets (keyed by node ID), reset to identity after layout and
    /// updated per scroll frame by the layout crate's `GpuStateManager`.
    pub sticky_current_transform_values: StampedMap<ComputedTransform3D>,
    /// Cursor sheen transform keys (keyed by material node ID), moving the material highlight
    /// toward the cursor when both sheen keys are present.
    pub sheen_transform_keys: StampedMap<TransformKey>,
    /// Where each sheen's highlight sits now: a translation to the cursor,
    /// logical px from the material's top-left.
    pub sheen_current_transform_values: StampedMap<ComputedTransform3D>,
    /// The sheen's eased strength, bound as the opacity of its layer.
    pub sheen_opacity_keys: StampedMap<OpacityKey>,
    /// Each sheen's eased strength now, 0 (none) to 1.
    pub sheen_current_opacity_values: StampedMap<f32>,
    /// Window material light color and intensity baked into sheen highlight stops (`None` uses
    /// the default light). Updated via [`Self::set_sheen_light`], which advances the stamp and
    /// display-list emission fingerprint.
    pub sheen_light: StampedValue<Option<(azul_css::props::basic::ColorU, f32)>>,
    /// Background color keys (keyed by node ID) for fading solid backgrounds bound via
    /// `DisplayList::color_bindings`, allowing per-frame color updates without display-list
    /// rebuilds.
    pub color_keys: StampedMap<ColorKey>,
    /// Current bound background color for each keyed node.
    pub current_color_values: StampedMap<azul_css::props::basic::ColorU>,
    /// Animation opacity keys (keyed by node ID).
    pub anim_opacity_keys: StampedMap<OpacityKey>,
    /// Current animation opacity values (keyed by node ID).
    pub anim_current_opacity_values: StampedMap<f32>,
    /// CSS opacity keys (keyed by node ID)
    pub opacity_keys: StampedMap<OpacityKey>,
    /// Current CSS opacity values (keyed by node ID)
    pub current_opacity_values: StampedMap<f32>,
    /// Vertical scrollbar opacity keys (keyed by DOM ID and scrollable node ID)
    pub scrollbar_v_opacity_keys: StampedMap<OpacityKey, (DomId, NodeId)>,
    /// Horizontal scrollbar opacity keys (keyed by DOM ID and scrollable node ID)
    pub scrollbar_h_opacity_keys: StampedMap<OpacityKey, (DomId, NodeId)>,
    /// Current vertical scrollbar opacity values
    pub scrollbar_v_opacity_values: StampedMap<f32, (DomId, NodeId)>,
    /// Current horizontal scrollbar opacity values
    pub scrollbar_h_opacity_values: StampedMap<f32, (DomId, NodeId)>,
    /// Stamp of the last explicit [`Self::note_value_write`] call (for non-value mutations such
    /// as `clear` or node rekeying), combined with every [`StampedMap`] and [`StampedValue`]
    /// stamp in [`Self::value_generation`].
    ///
    /// Every renderer-read bound value field added to this struct must use [`StampedMap`] or
    /// [`StampedValue`] and be included in `value_stamps` (enforced by
    /// `every_value_field_of_the_cache_is_stamped`).
    pub value_generation: u64,
    /// Test counter for CSS matrices resolved by `css_transform_of` (unread by renderers).
    pub css_matrices_built: WorkCount,
}

/// Represents a change to a GPU transform key.
///
/// These events are generated when synchronizing the cache with the `StyledDom`
/// and are used to update `WebRender`'s transform state efficiently.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum GpuTransformKeyEvent {
    /// A new transform was added to a node
    Added(NodeId, TransformKey, ComputedTransform3D),
    /// An existing transform was modified (includes old and new values)
    Changed(
        NodeId,
        TransformKey,
        ComputedTransform3D,
        ComputedTransform3D,
    ),
    /// A transform was removed from a node
    Removed(NodeId, TransformKey),
}

impl GpuValueCache {
    /// Creates an empty GPU value cache.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Combined write generation across all 24 [`StampedMap`] fields, `sheen_light`, and
    /// `value_generation` (`0` for an untouched cache; compare for equality only).
    ///
    /// Folds every stamp positionally (`g = g * STEP + stamp`) rather than taking the maximum
    /// so replacing a single map with an older clone or empty map still changes the combined
    /// generation.
    #[must_use]
    pub const fn value_generation(&self) -> u64 {
        const STEP: u64 = 0x9E37_79B9_7F4A_7C15;
        let stamps = self.value_stamps();
        let mut generation = self.value_generation;
        let mut i = 0;
        while i < stamps.len() {
            generation = generation.wrapping_mul(STEP).wrapping_add(stamps[i]);
            i += 1;
        }
        generation
    }

    /// Returns all 25 bound-value stamps (12 transform maps, 6 opacity maps, 2 color maps,
    /// 4 scrollbar-fade maps, and `sheen_light`), enforced against the struct definition by tests.
    const fn value_stamps(&self) -> [u64; 25] {
        [
            self.transform_keys.stamp(),
            self.current_transform_values.stamp(),
            self.h_transform_keys.stamp(),
            self.h_current_transform_values.stamp(),
            self.css_transform_keys.stamp(),
            self.css_current_transform_values.stamp(),
            self.anim_transform_keys.stamp(),
            self.anim_current_transform_values.stamp(),
            self.sticky_transform_keys.stamp(),
            self.sticky_current_transform_values.stamp(),
            self.sheen_transform_keys.stamp(),
            self.sheen_current_transform_values.stamp(),
            self.sheen_opacity_keys.stamp(),
            self.sheen_current_opacity_values.stamp(),
            self.sheen_light.stamp(),
            self.color_keys.stamp(),
            self.current_color_values.stamp(),
            self.anim_opacity_keys.stamp(),
            self.anim_current_opacity_values.stamp(),
            self.opacity_keys.stamp(),
            self.current_opacity_values.stamp(),
            self.scrollbar_v_opacity_keys.stamp(),
            self.scrollbar_h_opacity_keys.stamp(),
            self.scrollbar_v_opacity_values.stamp(),
            self.scrollbar_h_opacity_values.stamp(),
        ]
    }

    /// Advances `value_generation` for structural changes not covered by an individual
    /// [`StampedMap`] or [`StampedValue`] stamp (for example `clear` or rekeying).
    ///
    /// Do not call unconditionally on per-frame paths or renderers will stop skipping unchanged frames.
    pub fn note_value_write(&mut self) {
        self.value_generation = next_map_stamp();
    }

    // Write helpers: advance the write generation only when keys or values actually change.
    // Direct writes through `StampedMap::insert`/`remove`/`retain` follow the same rule.

    const fn transform_maps(
        &self,
        channel: TransformChannel,
    ) -> (&StampedMap<TransformKey>, &StampedMap<ComputedTransform3D>) {
        match channel {
            TransformChannel::ScrollbarVertical => {
                (&self.transform_keys, &self.current_transform_values)
            }
            TransformChannel::ScrollbarHorizontal => {
                (&self.h_transform_keys, &self.h_current_transform_values)
            }
            TransformChannel::Css => (&self.css_transform_keys, &self.css_current_transform_values),
            TransformChannel::Animation => {
                (&self.anim_transform_keys, &self.anim_current_transform_values)
            }
            TransformChannel::Sticky => {
                (&self.sticky_transform_keys, &self.sticky_current_transform_values)
            }
            TransformChannel::Sheen => {
                (&self.sheen_transform_keys, &self.sheen_current_transform_values)
            }
        }
    }

    const fn transform_maps_mut(
        &mut self,
        channel: TransformChannel,
    ) -> (&mut StampedMap<TransformKey>, &mut StampedMap<ComputedTransform3D>) {
        match channel {
            TransformChannel::ScrollbarVertical => {
                (&mut self.transform_keys, &mut self.current_transform_values)
            }
            TransformChannel::ScrollbarHorizontal => {
                (&mut self.h_transform_keys, &mut self.h_current_transform_values)
            }
            TransformChannel::Css => {
                (&mut self.css_transform_keys, &mut self.css_current_transform_values)
            }
            TransformChannel::Animation => {
                (&mut self.anim_transform_keys, &mut self.anim_current_transform_values)
            }
            TransformChannel::Sticky => {
                (&mut self.sticky_transform_keys, &mut self.sticky_current_transform_values)
            }
            TransformChannel::Sheen => {
                (&mut self.sheen_transform_keys, &mut self.sheen_current_transform_values)
            }
        }
    }

    /// What every transform write ends with: a CSS value written this way was
    /// not resolved from the cascade at a known size (`css_transform_sizes`),
    /// and a change moves the generation. Returns `changed`.
    fn wrote_transform(&mut self, channel: TransformChannel, node: NodeId, changed: bool) -> bool {
        if matches!(channel, TransformChannel::Css) {
            self.css_transform_sizes.remove(&node);
        }
        if changed {
            self.note_value_write();
        }
        changed
    }

    /// The key `node` has in `channel`.
    #[must_use]
    pub fn transform_key(&self, channel: TransformChannel, node: NodeId) -> Option<TransformKey> {
        self.transform_maps(channel).0.get(&node).copied()
    }

    /// The value `node` has in `channel` (its own, not the product of its
    /// channels: that is [`Self::reference_frame_of`]).
    #[must_use]
    pub fn transform_value(
        &self,
        channel: TransformChannel,
        node: NodeId,
    ) -> Option<ComputedTransform3D> {
        self.transform_maps(channel).1.get(&node).copied()
    }

    /// Every node that has a key in `channel`, with the key.
    pub fn transform_keys_of(
        &self,
        channel: TransformChannel,
    ) -> impl Iterator<Item = (NodeId, TransformKey)> + '_ {
        self.transform_maps(channel)
            .0
            .iter()
            .map(|(node, key)| (*node, *key))
    }

    /// Binds `node` to `key` in `channel` with `value`, replacing what it
    /// had. Returns whether the key or the value is another one now.
    pub fn set_transform(
        &mut self,
        channel: TransformChannel,
        node: NodeId,
        key: TransformKey,
        value: ComputedTransform3D,
    ) -> bool {
        let (keys, values) = self.transform_maps_mut(channel);
        let key_changed = keys.insert(node, key) != Some(key);
        let value_changed = values.insert(node, value) != Some(value);
        self.wrote_transform(channel, node, key_changed || value_changed)
    }

    /// Like [`Self::set_transform`], but only inserts if `node` has no key in `channel` yet;
    /// returns whether a new binding was added.
    pub fn register_transform(
        &mut self,
        channel: TransformChannel,
        node: NodeId,
        key: TransformKey,
        value: ComputedTransform3D,
    ) -> bool {
        let (keys, values) = self.transform_maps_mut(channel);
        if keys.contains_key(&node) {
            return false;
        }
        keys.insert(node, key);
        values.insert(node, value);
        self.wrote_transform(channel, node, true)
    }

    /// Gives `node` the value `value` in `channel` under the key it has, or
    /// under a new one: the write of a channel that keys its nodes itself
    /// (an animation tick, a drag). Returns the key.
    pub fn key_transform(
        &mut self,
        channel: TransformChannel,
        node: NodeId,
        value: ComputedTransform3D,
    ) -> TransformKey {
        let (keys, values) = self.transform_maps_mut(channel);
        // Not `entry()`: that is a `&mut` to the map inside, which restamps
        // the keys whether or not one is minted (`StampedMap`).
        let (key, minted) = keys.get(&node).copied().map_or_else(|| {
            let key = TransformKey::unique();
            keys.insert(node, key);
            (key, true)
        }, |key| (key, false));
        let value_changed = values.insert(node, value) != Some(value);
        self.wrote_transform(channel, node, minted || value_changed);
        key
    }

    /// Ensures `node` has a key in `channel` without modifying its value (used when keying a
    /// sheen layer before its cursor offset is set), returning the key.
    pub fn ensure_transform_key(&mut self, channel: TransformChannel, node: NodeId) -> TransformKey {
        let (keys, _) = self.transform_maps_mut(channel);
        // Check `get` before inserting because `entry()` calls `DerefMut` and always restamps
        // the `StampedMap`, even when the key already exists.
        if let Some(key) = keys.get(&node).copied() {
            return key;
        }
        let key = TransformKey::unique();
        keys.insert(node, key);
        self.wrote(true);
        key
    }

    /// Sets `value` for `node` in `channel` without altering its key (values without keys are
    /// unbound), returning the previous value.
    pub fn set_transform_value(
        &mut self,
        channel: TransformChannel,
        node: NodeId,
        value: ComputedTransform3D,
    ) -> Option<ComputedTransform3D> {
        let (_, values) = self.transform_maps_mut(channel);
        let old = values.insert(node, value);
        self.wrote_transform(channel, node, old != Some(value));
        old
    }

    /// Takes `node` out of `channel`, key and value. Returns the key it had.
    pub fn remove_transform(
        &mut self,
        channel: TransformChannel,
        node: NodeId,
    ) -> Option<TransformKey> {
        let (keys, values) = self.transform_maps_mut(channel);
        let key = keys.remove(&node);
        let had_value = values.remove(&node).is_some();
        self.wrote_transform(channel, node, key.is_some() || had_value);
        key
    }

    /// Keeps in `channel` the nodes `keep` holds for, keys and values.
    pub fn retain_transforms(
        &mut self,
        channel: TransformChannel,
        mut keep: impl FnMut(NodeId) -> bool,
    ) {
        let (keys, values) = self.transform_maps_mut(channel);
        let before = keys.len() + values.len();
        keys.retain(|node, _| keep(*node));
        values.retain(|node, _| keep(*node));
        let changed = keys.len() + values.len() != before;
        if matches!(channel, TransformChannel::Css) {
            let Self {
                ref css_current_transform_values,
                ref mut css_transform_sizes,
                ..
            } = *self;
            css_transform_sizes.retain(|node, _| css_current_transform_values.contains_key(node));
        }
        if changed {
            self.note_value_write();
        }
    }

    /// Empties `channel`.
    pub fn clear_transforms(&mut self, channel: TransformChannel) {
        self.retain_transforms(channel, |_| false);
    }

    const fn opacity_maps(
        &self,
        channel: OpacityChannel,
    ) -> (&StampedMap<OpacityKey>, &StampedMap<f32>) {
        match channel {
            OpacityChannel::Css => (&self.opacity_keys, &self.current_opacity_values),
            OpacityChannel::Animation => {
                (&self.anim_opacity_keys, &self.anim_current_opacity_values)
            }
            OpacityChannel::Sheen => (&self.sheen_opacity_keys, &self.sheen_current_opacity_values),
        }
    }

    const fn opacity_maps_mut(
        &mut self,
        channel: OpacityChannel,
    ) -> (&mut StampedMap<OpacityKey>, &mut StampedMap<f32>) {
        match channel {
            OpacityChannel::Css => (&mut self.opacity_keys, &mut self.current_opacity_values),
            OpacityChannel::Animation => {
                (&mut self.anim_opacity_keys, &mut self.anim_current_opacity_values)
            }
            OpacityChannel::Sheen => {
                (&mut self.sheen_opacity_keys, &mut self.sheen_current_opacity_values)
            }
        }
    }

    /// Moves the generation when `changed`; returns `changed`.
    fn wrote(&mut self, changed: bool) -> bool {
        if changed {
            self.note_value_write();
        }
        changed
    }

    /// The opacity key `node` has in `channel`.
    #[must_use]
    pub fn opacity_key(&self, channel: OpacityChannel, node: NodeId) -> Option<OpacityKey> {
        self.opacity_maps(channel).0.get(&node).copied()
    }

    /// The opacity `node` has in `channel` (its own, not the product a layer
    /// is painted at).
    #[must_use]
    pub fn opacity_value(&self, channel: OpacityChannel, node: NodeId) -> Option<f32> {
        self.opacity_maps(channel).1.get(&node).copied()
    }

    /// Binds `node` to `key` in `channel` with `value`, replacing what it
    /// had. Returns whether the key or the value is another one now.
    pub fn set_opacity(
        &mut self,
        channel: OpacityChannel,
        node: NodeId,
        key: OpacityKey,
        value: f32,
    ) -> bool {
        let (keys, values) = self.opacity_maps_mut(channel);
        let key_changed = keys.insert(node, key) != Some(key);
        let value_changed = values.insert(node, value) != Some(value);
        self.wrote(key_changed || value_changed)
    }

    /// Gives `node` the opacity `value` in `channel` under the key it has, or
    /// under a new one. Returns the key.
    pub fn key_opacity(&mut self, channel: OpacityChannel, node: NodeId, value: f32) -> OpacityKey {
        let (keys, values) = self.opacity_maps_mut(channel);
        // Not `entry()`: that is a `&mut` to the map inside, which restamps
        // the keys whether or not one is minted (`StampedMap`).
        let (key, minted) = keys.get(&node).copied().map_or_else(|| {
            let key = OpacityKey::unique();
            keys.insert(node, key);
            (key, true)
        }, |key| (key, false));
        let value_changed = values.insert(node, value) != Some(value);
        self.wrote(minted || value_changed);
        key
    }

    /// Gives `node` an opacity key in `channel` when it has none, and leaves
    /// its value alone. Returns the key.
    pub fn ensure_opacity_key(&mut self, channel: OpacityChannel, node: NodeId) -> OpacityKey {
        let (keys, _) = self.opacity_maps_mut(channel);
        // Looked up first, not `entry()` (see `ensure_transform_key`).
        if let Some(key) = keys.get(&node).copied() {
            return key;
        }
        let key = OpacityKey::unique();
        keys.insert(node, key);
        self.wrote(true);
        key
    }

    /// Every node that has an opacity key in `channel`, with the key.
    pub fn opacity_keys_of(
        &self,
        channel: OpacityChannel,
    ) -> impl Iterator<Item = (NodeId, OpacityKey)> + '_ {
        self.opacity_maps(channel)
            .0
            .iter()
            .map(|(node, key)| (*node, *key))
    }

    /// Writes the opacity `value` for `node` in `channel` and leaves its key
    /// alone. Returns the value it had.
    pub fn set_opacity_value(
        &mut self,
        channel: OpacityChannel,
        node: NodeId,
        value: f32,
    ) -> Option<f32> {
        let (_, values) = self.opacity_maps_mut(channel);
        let old = values.insert(node, value);
        self.wrote(old != Some(value));
        old
    }

    /// Takes `node` out of `channel`, key and value. Returns the key it had.
    pub fn remove_opacity(&mut self, channel: OpacityChannel, node: NodeId) -> Option<OpacityKey> {
        let (keys, values) = self.opacity_maps_mut(channel);
        let key = keys.remove(&node);
        let had_value = values.remove(&node).is_some();
        self.wrote(key.is_some() || had_value);
        key
    }

    /// Keeps in `channel` the nodes `keep` holds for, keys and values.
    pub fn retain_opacities(&mut self, channel: OpacityChannel, mut keep: impl FnMut(NodeId) -> bool) {
        let (keys, values) = self.opacity_maps_mut(channel);
        let before = keys.len() + values.len();
        keys.retain(|node, _| keep(*node));
        values.retain(|node, _| keep(*node));
        let changed = keys.len() + values.len() != before;
        self.wrote(changed);
    }

    /// Empties `channel`.
    pub fn clear_opacities(&mut self, channel: OpacityChannel) {
        self.retain_opacities(channel, |_| false);
    }

    const fn scrollbar_opacity_maps_mut(
        &mut self,
        orientation: ScrollbarOrientation,
    ) -> (
        &mut StampedMap<OpacityKey, (DomId, NodeId)>,
        &mut StampedMap<f32, (DomId, NodeId)>,
    ) {
        match orientation {
            ScrollbarOrientation::Vertical => (
                &mut self.scrollbar_v_opacity_keys,
                &mut self.scrollbar_v_opacity_values,
            ),
            ScrollbarOrientation::Horizontal => (
                &mut self.scrollbar_h_opacity_keys,
                &mut self.scrollbar_h_opacity_values,
            ),
        }
    }

    /// The opacity key of the `orientation` scrollbar of `node` in `dom`.
    #[must_use]
    pub fn scrollbar_opacity_key(
        &self,
        orientation: ScrollbarOrientation,
        dom: DomId,
        node: NodeId,
    ) -> Option<OpacityKey> {
        let keys = match orientation {
            ScrollbarOrientation::Vertical => &self.scrollbar_v_opacity_keys,
            ScrollbarOrientation::Horizontal => &self.scrollbar_h_opacity_keys,
        };
        keys.get(&(dom, node)).copied()
    }

    /// The opacity of the `orientation` scrollbar of `node` in `dom`.
    #[must_use]
    pub fn scrollbar_opacity(
        &self,
        orientation: ScrollbarOrientation,
        dom: DomId,
        node: NodeId,
    ) -> Option<f32> {
        let values = match orientation {
            ScrollbarOrientation::Vertical => &self.scrollbar_v_opacity_values,
            ScrollbarOrientation::Horizontal => &self.scrollbar_h_opacity_values,
        };
        values.get(&(dom, node)).copied()
    }

    /// Binds the `orientation` scrollbar of `node` in `dom` to `key` at
    /// `value`, replacing what it had. Returns whether anything changed.
    pub fn set_scrollbar_opacity(
        &mut self,
        orientation: ScrollbarOrientation,
        dom: DomId,
        node: NodeId,
        key: OpacityKey,
        value: f32,
    ) -> bool {
        let (keys, values) = self.scrollbar_opacity_maps_mut(orientation);
        let key_changed = keys.insert((dom, node), key) != Some(key);
        let value_changed = values.insert((dom, node), value) != Some(value);
        self.wrote(key_changed || value_changed)
    }

    /// Like [`Self::set_scrollbar_opacity`], but only inserts if the scrollbar has no key yet;
    /// returns whether a new binding was added.
    pub fn register_scrollbar_opacity(
        &mut self,
        orientation: ScrollbarOrientation,
        dom: DomId,
        node: NodeId,
        key: OpacityKey,
        value: f32,
    ) -> bool {
        let (keys, values) = self.scrollbar_opacity_maps_mut(orientation);
        if keys.contains_key(&(dom, node)) {
            return false;
        }
        keys.insert((dom, node), key);
        values.insert((dom, node), value);
        self.wrote(true)
    }

    /// Writes the opacity of the `orientation` scrollbar of `node` in `dom`
    /// and leaves its key alone. Returns the value it had.
    pub fn set_scrollbar_opacity_value(
        &mut self,
        orientation: ScrollbarOrientation,
        dom: DomId,
        node: NodeId,
        value: f32,
    ) -> Option<f32> {
        let (_, values) = self.scrollbar_opacity_maps_mut(orientation);
        let old = values.insert((dom, node), value);
        self.wrote(old != Some(value));
        old
    }

    /// Takes the `orientation` scrollbar of `node` in `dom` out, key and
    /// value. Returns the key it had.
    pub fn remove_scrollbar_opacity(
        &mut self,
        orientation: ScrollbarOrientation,
        dom: DomId,
        node: NodeId,
    ) -> Option<OpacityKey> {
        let (keys, values) = self.scrollbar_opacity_maps_mut(orientation);
        let key = keys.remove(&(dom, node));
        let had_value = values.remove(&(dom, node)).is_some();
        self.wrote(key.is_some() || had_value);
        key
    }

    /// Returns the background color key for `node`.
    #[must_use]
    pub fn color_key(&self, node: NodeId) -> Option<ColorKey> {
        self.color_keys.get(&node).copied()
    }

    /// Returns the current bound background color for `node`.
    #[must_use]
    pub fn color_value(&self, node: NodeId) -> Option<azul_css::props::basic::ColorU> {
        self.current_color_values.get(&node).copied()
    }

    /// Iterates over all nodes bound to a background color key.
    pub fn color_keys_of(&self) -> impl Iterator<Item = (NodeId, ColorKey)> + '_ {
        self.color_keys.iter().map(|(node, key)| (*node, *key))
    }

    /// Sets `node`'s background color to `value`, reusing its existing key or minting a new one.
    pub fn key_color(&mut self, node: NodeId, value: azul_css::props::basic::ColorU) -> ColorKey {
        // Not `entry()`: it restamps the keys whether or not one is minted.
        let (key, minted) = if let Some(key) = self.color_keys.get(&node).copied() { (key, false) } else {
            let key = ColorKey::unique();
            self.color_keys.insert(node, key);
            (key, true)
        };
        let value_changed = self.current_color_values.insert(node, value) != Some(value);
        self.wrote(minted || value_changed);
        key
    }

    /// Sets `node`'s bound background color without altering its key, returning the previous color.
    pub fn set_color_value(
        &mut self,
        node: NodeId,
        value: azul_css::props::basic::ColorU,
    ) -> Option<azul_css::props::basic::ColorU> {
        let old = self.current_color_values.insert(node, value);
        self.wrote(old != Some(value));
        old
    }

    /// Removes `node`'s background color key and value, returning the previous key.
    pub fn remove_color(&mut self, node: NodeId) -> Option<ColorKey> {
        let key = self.color_keys.remove(&node);
        let had_value = self.current_color_values.remove(&node).is_some();
        self.wrote(key.is_some() || had_value);
        key
    }

    /// Keeps the bound backgrounds of the nodes `keep` holds for.
    pub fn retain_colors(&mut self, mut keep: impl FnMut(NodeId) -> bool) {
        let before = self.color_keys.len() + self.current_color_values.len();
        self.color_keys.retain(|node, _| keep(*node));
        self.current_color_values.retain(|node, _| keep(*node));
        let changed = self.color_keys.len() + self.current_color_values.len() != before;
        self.wrote(changed);
    }

    /// Sets the light the sheens shine in ([`Self::sheen_light`]). Returns
    /// whether it is another one.
    pub fn set_sheen_light(&mut self, light: Option<(azul_css::props::basic::ColorU, f32)>) -> bool {
        // The light stamps itself (`StampedValue::set`).
        self.sheen_light.set(light)
    }

    /// Drops every key and every value.
    pub fn clear(&mut self) {
        *self = Self::default();
        // Empty maps carry stamp 0: the note makes the emptied cache another
        // generation than the one it had (and than any it had before).
        self.note_value_write();
    }

    /// Passes every node-keyed map in this cache to `rekey` so node IDs are updated
    /// consistently across all channels after a DOM rebuild.
    pub fn rekey_nodes(&mut self, rekey: &mut impl RekeyNodes) {
        // `&mut *map`: the map inside a `StampedMap`, which is restamped by
        // handing it out.
        rekey.node_map(&mut *self.transform_keys);
        rekey.node_map(&mut *self.current_transform_values);
        rekey.node_map(&mut *self.h_transform_keys);
        rekey.node_map(&mut *self.h_current_transform_values);
        rekey.node_map(&mut *self.css_transform_keys);
        rekey.node_map(&mut *self.css_current_transform_values);
        rekey.node_map(&mut self.css_transform_sizes);
        rekey.node_map(&mut *self.anim_transform_keys);
        rekey.node_map(&mut *self.anim_current_transform_values);
        rekey.node_map(&mut *self.sticky_transform_keys);
        rekey.node_map(&mut *self.sticky_current_transform_values);
        rekey.node_map(&mut *self.sheen_transform_keys);
        rekey.node_map(&mut *self.sheen_current_transform_values);
        rekey.node_map(&mut *self.sheen_opacity_keys);
        rekey.node_map(&mut *self.sheen_current_opacity_values);
        rekey.node_map(&mut *self.color_keys);
        rekey.node_map(&mut *self.current_color_values);
        rekey.node_map(&mut *self.anim_opacity_keys);
        rekey.node_map(&mut *self.anim_current_opacity_values);
        rekey.node_map(&mut *self.opacity_keys);
        rekey.node_map(&mut *self.current_opacity_values);
        rekey.dom_node_map(&mut *self.scrollbar_v_opacity_keys);
        rekey.dom_node_map(&mut *self.scrollbar_h_opacity_keys);
        rekey.dom_node_map(&mut *self.scrollbar_v_opacity_values);
        rekey.dom_node_map(&mut *self.scrollbar_h_opacity_values);
        self.note_value_write();
    }

    /// Returns the composed reference frame `(key, matrix)` for `node`, or `None` if no
    /// transform channel has both a key and a value.
    ///
    /// Shared by display-list emission (`PushReferenceFrame`), hit testing, and both renderers.
    /// Each node receives at most one reference frame across the CSS, animation, and sticky
    /// channels (in priority order): its key is the first active channel's key, and its matrix is
    /// `css.then(anim).then(sticky)` in the node's top-left local coordinate space (matching
    /// [`Self::for_each_bound_value`]).
    #[must_use]
    pub fn reference_frame_of(&self, node: NodeId) -> Option<(TransformKey, ComputedTransform3D)> {
        let css = self
            .css_transform_keys
            .get(&node)
            .zip(self.css_current_transform_values.get(&node))
            .map(|(key, transform)| (*key, *transform));
        self.frame_of_channels(node, css, None)
    }

    /// Whether `node` has a channel of transforms of its own: a key in the CSS, the animation or
    /// the sticky map. Display-list emission wraps such a node in a reference frame, and what
    /// the node paints (with everything inside it) is placed by the frame's matrix, not by the
    /// node's laid-out position alone.
    #[must_use]
    pub fn has_transform_channel(&self, node: NodeId) -> bool {
        self.css_transform_keys.contains_key(&node)
            || self.anim_transform_keys.contains_key(&node)
            || self.sticky_transform_keys.contains_key(&node)
    }

    /// Whether any node has a channel of transforms ([`Self::has_transform_channel`]): a page
    /// without one needs no walk to find the nodes that have.
    #[must_use]
    pub fn any_transform_channel(&self) -> bool {
        !(self.css_transform_keys.is_empty()
            && self.anim_transform_keys.is_empty()
            && self.sticky_transform_keys.is_empty())
    }

    /// The one frame of `node` ([`Self::reference_frame_of`]) with `css` as
    /// its CSS channel: the first channel's key and the product of the
    /// channels in the order CSS, animation, sticky.
    fn frame_of_channels(
        &self,
        node: NodeId,
        css: Option<(TransformKey, ComputedTransform3D)>,
        sticky_now: Option<ComputedTransform3D>,
    ) -> Option<(TransformKey, ComputedTransform3D)> {
        // The two other channels are empty in almost every DOM: no lookup then.
        let animation = if self.anim_current_transform_values.is_empty() {
            None
        } else {
            self.anim_transform_keys
                .get(&node)
                .zip(self.anim_current_transform_values.get(&node))
                .map(|(key, transform)| (*key, *transform))
        };
        let sticky = if self.sticky_current_transform_values.is_empty() {
            None
        } else {
            self.sticky_transform_keys
                .get(&node)
                .zip(sticky_now.as_ref().or_else(|| self.sticky_current_transform_values.get(&node)))
                .map(|(key, transform)| (*key, *transform))
        };
        let mut frame: Option<(TransformKey, ComputedTransform3D)> = None;
        for (key, transform) in [css, animation, sticky].into_iter().flatten() {
            frame = Some(match frame {
                None => (key, transform),
                Some((first_key, so_far)) => (first_key, so_far.then(&transform)),
            });
        }
        frame
    }

    /// Returns the stamps of the six CSS, animation, and sticky transform maps read by
    /// [`Self::reference_frame_of`].
    #[must_use]
    pub const fn transform_stamps(&self) -> [u64; 6] {
        [
            self.css_transform_keys.stamp(),
            self.css_current_transform_values.stamp(),
            self.anim_transform_keys.stamp(),
            self.anim_current_transform_values.stamp(),
            self.sticky_transform_keys.stamp(),
            self.sticky_current_transform_values.stamp(),
        ]
    }

    /// Like [`Self::reference_frame_of`], resolving the CSS transform against `size` (border
    /// box, logical px) when `size` differs from the cached resolution size.
    ///
    /// Reuses the cached matrix in steady state when `size` matches; `styled_dom` must match
    /// the DOM last passed to [`Self::synchronize_with_sizes`].
    #[must_use]
    pub fn reference_frame_at(
        &self,
        styled_dom: &StyledDom,
        node: NodeId,
        size: (f32, f32),
    ) -> Option<(TransformKey, ComputedTransform3D)> {
        self.reference_frame_with_sticky(styled_dom, node, size, None)
    }

    /// [`Self::reference_frame_at`] with `sticky` as the value of the sticky channel of `node`,
    /// where `Some`: a list built in a layout pass is built before the channel has been written for
    /// the boxes that pass placed, and takes the value from the pass itself. The channel keeps its
    /// key; only the value it holds is not read.
    #[must_use]
    pub fn reference_frame_with_sticky(
        &self,
        styled_dom: &StyledDom,
        node: NodeId,
        size: (f32, f32),
        sticky: Option<ComputedTransform3D>,
    ) -> Option<(TransformKey, ComputedTransform3D)> {
        let css = self
            .css_transform_keys
            .get(&node)
            .zip(self.css_current_transform_values.get(&node))
            .and_then(|(key, live)| {
                // The value the cache holds was resolved against this very
                // size from this cascade (`css_transform_sizes`): it is the
                // matrix a build would give, without the build.
                let at_size = if self.css_transform_sizes.get(&node) == Some(&size) {
                    Some(*live)
                } else {
                    Self::css_transform_of(styled_dom, node, size, &self.css_matrices_built)
                };
                at_size.map(|transform| (*key, transform))
            });
        // The CSS channel at this pass's size, with the node's other channels
        // on top of it; a node whose cascade holds no transform any more
        // keeps what the cache has for it until the next sync removes it.
        css.map_or_else(
            || self.frame_of_channels(node, None, sticky),
            |css| self.frame_of_channels(node, Some(css), sticky),
        )
    }

    /// The matrix `node` is painted with now ([`Self::reference_frame_of`]),
    /// `None` when it is painted untransformed.
    #[must_use]
    pub fn painted_transform_of(&self, node: NodeId) -> Option<ComputedTransform3D> {
        self.reference_frame_of(node).map(|(_, transform)| transform)
    }

    /// Computes an order-normalized fingerprint of active GPU key populations and bindings
    /// consumed during display-list emission (excluding live animated values).
    ///
    /// Included in display-list cache keys so adding/removing GPU keys invalidates cached lists
    /// while per-tick value updates keep reusing the cached display list.
    #[must_use]
    pub fn dl_emission_fingerprint(&self) -> u64 {
        const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;
        let mut entries: Vec<(u8, u64, u64)> = Vec::with_capacity(
            self.css_transform_keys.len()
                + self.anim_transform_keys.len()
                + self.css_current_transform_values.len()
                + self.anim_current_transform_values.len()
                + self.transform_keys.len()
                + self.h_transform_keys.len()
                + self.scrollbar_v_opacity_keys.len()
                + self.scrollbar_h_opacity_keys.len()
                + self.opacity_keys.len()
                + self.current_opacity_values.len()
                + self.sticky_transform_keys.len()
                + self.sheen_transform_keys.len()
                + self.sheen_opacity_keys.len(),
        );
        for (n, k) in &self.css_transform_keys {
            entries.push((0, n.index() as u64, k.id as u64));
        }
        for n in self.css_current_transform_values.keys() {
            entries.push((1, n.index() as u64, 0));
        }
        for (n, k) in &self.anim_transform_keys {
            entries.push((2, n.index() as u64, k.id as u64));
        }
        for n in self.anim_current_transform_values.keys() {
            entries.push((3, n.index() as u64, 0));
        }
        for (n, k) in &self.transform_keys {
            entries.push((4, n.index() as u64, k.id as u64));
        }
        for (n, k) in &self.h_transform_keys {
            entries.push((5, n.index() as u64, k.id as u64));
        }
        for ((d, n), k) in &self.scrollbar_v_opacity_keys {
            entries.push((6, (d.inner as u64) << 32 | n.index() as u64, k.id as u64));
        }
        for ((d, n), k) in &self.scrollbar_h_opacity_keys {
            entries.push((7, (d.inner as u64) << 32 | n.index() as u64, k.id as u64));
        }
        // Animated opacity binds `PushOpacity.opacity_key`, so its population
        // shapes the emitted list the same way animated transforms do.
        for (n, k) in &self.anim_opacity_keys {
            entries.push((8, n.index() as u64, k.id as u64));
        }
        for n in self.anim_current_opacity_values.keys() {
            entries.push((9, n.index() as u64, 0));
        }
        // So does the CSS `opacity` channel: `PushOpacity` binds a node's CSS
        // key when it has no animation key (an `opacity` tween then steps by
        // value alone, `refresh_opacity_value_of`).
        for (n, k) in &self.opacity_keys {
            entries.push((10, n.index() as u64, k.id as u64));
        }
        for n in self.current_opacity_values.keys() {
            entries.push((11, n.index() as u64, 0));
        }
        // A sticky box opens a reference frame exactly when it has a key
        // (its value always exists with it).
        for (n, k) in &self.sticky_transform_keys {
            entries.push((12, n.index() as u64, k.id as u64));
        }
        // A material opens its sheen layer exactly when it has both keys.
        for (n, k) in &self.sheen_transform_keys {
            entries.push((13, n.index() as u64, k.id as u64));
        }
        for (n, k) in &self.sheen_opacity_keys {
            entries.push((14, n.index() as u64, k.id as u64));
        }
        // A background rect is bound to a color key when its node is in `color_keys`.
        for (n, k) in &self.color_keys {
            entries.push((16, n.index() as u64, k.id as u64));
        }
        // ...in the color of the window's light, baked into its stops.
        if let Some((c, intensity)) = *self.sheen_light {
            let rgba = u64::from(u32::from_be_bytes([c.r, c.g, c.b, c.a]));
            entries.push((15, rgba, u64::from(intensity.to_bits())));
        }
        entries.sort_unstable();
        // Hand-rolled FNV-1a over sorted entries for `no_std` compatibility.
        let mut h: u64 = FNV_OFFSET;
        for (tag, a, b) in entries {
            for word in [u64::from(tag), a, b] {
                h ^= word;
                h = h.wrapping_mul(FNV_PRIME);
            }
        }
        // An empty population must not collide with "no cache entry" sentinels
        // downstream; FNV_OFFSET is a fine non-zero value for it.
        h
    }

    /// Yields every active transform and opacity binding by key ID for both the CPU renderer
    /// and `WebRender` dynamic properties.
    ///
    /// Covers scrollbar thumbs/fades (for `dom_id`), CSS `transform`/`opacity`, animation, and
    /// sticky channels so value updates without display-list rebuilds reach both backends.
    pub fn for_each_bound_value(
        &self,
        dom_id: DomId,
        mut on_transform: impl FnMut(usize, &ComputedTransform3D),
        mut on_opacity: impl FnMut(usize, f32),
    ) {
        for (node_id, key) in &self.transform_keys {
            if let Some(value) = self.current_transform_values.get(node_id) {
                on_transform(key.id, value);
            }
        }
        for (node_id, key) in &self.h_transform_keys {
            if let Some(value) = self.h_current_transform_values.get(node_id) {
                on_transform(key.id, value);
            }
        }
        // Bind the composed multi-channel product under the node's primary channel key
        // (CSS > animation > sticky); secondary channel keys carry their own channel values.
        let animated = !self.anim_current_transform_values.is_empty();
        let stuck = !self.sticky_current_transform_values.is_empty();
        // Animation keys are separate from CSS keys because `synchronize` evicts unbacked entries
        // from `css_transform_keys`.
        for (node_id, key) in &self.anim_transform_keys {
            if let Some(value) = self.anim_current_transform_values.get(node_id) {
                // The animation key is the frame key of a node without a CSS
                // transform; its product differs from its own value only when
                // the node is sticky as well.
                let product = if stuck {
                    self.reference_frame_of(*node_id)
                        .filter(|(frame_key, _)| frame_key == key)
                        .map(|(_, product)| product)
                } else {
                    None
                };
                match product {
                    Some(product) => on_transform(key.id, &product),
                    None => on_transform(key.id, value),
                }
            }
        }
        for (node_id, key) in &self.css_transform_keys {
            if let Some(value) = self.css_current_transform_values.get(node_id) {
                if animated || stuck {
                    // The CSS key is its node's frame key whenever it has a value.
                    let product = self
                        .reference_frame_of(*node_id)
                        .map_or(*value, |(_, product)| product);
                    on_transform(key.id, &product);
                } else {
                    on_transform(key.id, value);
                }
            }
        }
        for (node_id, key) in &self.sticky_transform_keys {
            if let Some(value) = self.sticky_current_transform_values.get(node_id) {
                on_transform(key.id, value);
            }
        }
        for (node_id, key) in &self.sheen_transform_keys {
            if let Some(value) = self.sheen_current_transform_values.get(node_id) {
                on_transform(key.id, value);
            }
        }
        for (node_id, key) in &self.sheen_opacity_keys {
            if let Some(&value) = self.sheen_current_opacity_values.get(node_id) {
                on_opacity(key.id, value);
            }
        }
        // Opacity composition mirrors transforms: bind under the animation key when present,
        // multiplying CSS and animation opacity so translucent nodes preserve CSS opacity.
        for (node_id, key) in &self.anim_opacity_keys {
            if let Some(&value) = self.anim_current_opacity_values.get(node_id) {
                let css = if self.current_opacity_values.is_empty() {
                    None
                } else {
                    self.current_opacity_values.get(node_id)
                };
                on_opacity(key.id, css.map_or(value, |css| value * css));
            }
        }
        for (node_id, key) in &self.opacity_keys {
            if let Some(&value) = self.current_opacity_values.get(node_id) {
                on_opacity(key.id, value);
            }
        }
        for ((d, node_id), key) in &self.scrollbar_v_opacity_keys {
            if *d == dom_id {
                if let Some(&value) = self.scrollbar_v_opacity_values.get(&(*d, *node_id)) {
                    on_opacity(key.id, value);
                }
            }
        }
        for ((d, node_id), key) in &self.scrollbar_h_opacity_keys {
            if *d == dom_id {
                if let Some(&value) = self.scrollbar_h_opacity_values.get(&(*d, *node_id)) {
                    on_opacity(key.id, value);
                }
            }
        }
    }

    /// Yields every bound background color by key ID ([`Self::color_keys`]) for both renderers.
    pub fn for_each_bound_color(&self, mut on_color: impl FnMut(usize, azul_css::props::basic::ColorU)) {
        for (node_id, key) in &self.color_keys {
            if let Some(&value) = self.current_color_values.get(node_id) {
                on_color(key.id, value);
            }
        }
    }

    /// Synchronizes the cache with the current `StyledDom`, generating change events
    /// for CSS transform and opacity additions, modifications, and removals.
    ///
    /// Split into read-only `compute_*_events` passes (which diff against the cache)
    /// and `apply_*_events` passes (which mutate it).
    #[must_use]
    pub fn synchronize(&mut self, styled_dom: &StyledDom) -> GpuEventChanges {
        self.synchronize_with_sizes(styled_dom, &|_| None)
    }

    /// Synchronizes the cache with `styled_dom`, resolving `transform-origin` and
    /// `translate()` percentages against `node_size` (border-box size in logical px).
    ///
    /// Pass the previous layout's sizes before layout runs (or `&|_| None` to resolve
    /// percentage origins to `0`), then call [`Self::refresh_transform_values`] after layout.
    #[must_use]
    pub fn synchronize_with_sizes(
        &mut self,
        styled_dom: &StyledDom,
        node_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
    ) -> GpuEventChanges {
        Self::init_simd_features();

        // Every node with a CSS transform and the size its matrix was just
        // resolved against (one build per node: the only one of this pass
        // when the layout that follows keeps the node's size).
        let mut resolved_at: Vec<(NodeId, (f32, f32))> =
            Vec::with_capacity(self.css_transform_keys.len());
        let transform_key_changes =
            self.compute_transform_events(styled_dom, node_size, &mut resolved_at);
        self.apply_transform_events(&transform_key_changes);
        for (node_id, size) in resolved_at {
            if self.css_transform_sizes.get(&node_id) != Some(&size) {
                self.css_transform_sizes.insert(node_id, size);
            }
        }

        let opacity_key_changes = self.compute_opacity_events(styled_dom);
        self.apply_opacity_events(&opacity_key_changes);

        self.sync_sticky_keys(styled_dom);

        GpuEventChanges {
            transform_key_changes,
            opacity_key_changes,
            scrollbar_opacity_changes: Vec::new(), // Filled by separate synchronization
        }
    }

    /// Gives every `position: sticky` node of `styled_dom` a key in the
    /// sticky channel (its value the identity until a scroll moves the box)
    /// and drops the keys of nodes that are no longer sticky. Read from the
    /// compact cache where it exists (one byte per node); a node in an
    /// interaction state, or a DOM without the cache, walks the cascade.
    fn sync_sticky_keys(&mut self, styled_dom: &StyledDom) {
        use azul_css::props::layout::LayoutPosition;

        let cache = styled_dom.get_css_property_cache();
        let node_data = styled_dom.node_data.as_container();
        let states = styled_dom.styled_nodes.as_container();
        let mut sticky: Vec<NodeId> = Vec::new();
        for index in 0..node_data.len() {
            let node = NodeId::new(index);
            let state = &states[node].styled_node_state;
            let position = match cache.compact_cache.as_ref() {
                Some(cc) if state.is_normal() => cc.get_position(index),
                _ => cache
                    .get_position(&node_data[node], &node, state)
                    .and_then(|p| p.get_property().copied())
                    .unwrap_or_default(),
            };
            if position == LayoutPosition::Sticky {
                sticky.push(node);
            }
        }
        if sticky.is_empty() && self.sticky_transform_keys.is_empty() {
            return;
        }
        // `sticky` is sorted by node order, so `binary_search` runs in O(log n) while
        // `retain_transforms` updates the write generation.
        self.retain_transforms(TransformChannel::Sticky, |node| {
            sticky.binary_search(&node).is_ok()
        });
        for node in sticky {
            if !self.sticky_transform_keys.contains_key(&node) {
                self.set_transform(
                    TransformChannel::Sticky,
                    node,
                    TransformKey::unique(),
                    ComputedTransform3D::IDENTITY,
                );
            }
        }
    }

    /// One-time CPU feature detection (SSE/AVX) for the transform math fast paths.
    #[allow(clippy::missing_const_for_fn)] // non-x86_64 body is empty; x86_64 reads the CPU
    fn init_simd_features() {
        detect_cpu_features();
    }

    /// Computes CSS-transform change events against the cached values (read-only).
    /// The node's CSS `transform` as a matrix, with percentages resolved
    /// against `size` (its border box, logical px); `None` when the node
    /// has no transform.
    fn css_transform_of(
        styled_dom: &StyledDom,
        node_id: NodeId,
        size: (f32, f32),
        built: &WorkCount,
    ) -> Option<ComputedTransform3D> {
        let css_property_cache = styled_dom.get_css_property_cache();
        let node_data = &styled_dom.node_data.as_container()[node_id];
        let styled_node_state = &styled_dom.styled_nodes.as_container()[node_id].styled_node_state;
        let transform_prop =
            css_property_cache.get_transform(node_data, &node_id, styled_node_state);
        let t = transform_prop.as_ref().and_then(|v| v.get_property())?;
        built.bump();
        let default_transform_origin = StyleTransformOrigin::default();
        let transform_origin =
            css_property_cache.get_transform_origin(node_data, &node_id, styled_node_state);
        let transform_origin = transform_origin
            .as_ref()
            .and_then(|o| o.get_property())
            .unwrap_or(&default_transform_origin);
        Some(ComputedTransform3D::from_style_transform_vec(
            t.as_ref(),
            transform_origin,
            size.0,
            size.1,
            RotationMode::ForWebRender,
        ))
    }

    /// Recomputes cached CSS transforms after layout for nodes whose border-box size changed
    /// since [`Self::synchronize_with_sizes`], returning the number of updated matrices.
    ///
    /// Unchanged node sizes reuse their cached matrix without re-evaluating the cascade.
    pub fn refresh_transform_values(
        &mut self,
        styled_dom: &StyledDom,
        node_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
    ) -> usize {
        let node_count = styled_dom.node_data.len();
        // Collect only keyed nodes whose size changed or lacks a resolved entry.
        let mut stale: Vec<(NodeId, (f32, f32))> = Vec::new();
        for node_id in self.css_transform_keys.keys() {
            if node_id.index() >= node_count {
                continue;
            }
            let Some(size) = node_size(*node_id) else {
                continue;
            };
            if self.css_transform_sizes.get(node_id) == Some(&size)
                && self.css_current_transform_values.contains_key(node_id)
            {
                continue;
            }
            stale.push((*node_id, size));
        }
        let mut changed = 0;
        for (node_id, size) in stale {
            let Some(fresh) =
                Self::css_transform_of(styled_dom, node_id, size, &self.css_matrices_built)
            else {
                continue;
            };
            self.css_transform_sizes.insert(node_id, size);
            if self.css_current_transform_values.get(&node_id) != Some(&fresh) {
                self.css_current_transform_values.insert(node_id, fresh);
                changed += 1;
            }
        }
        if changed > 0 {
            self.note_value_write();
        }
        changed
    }

    /// Re-evaluates `node_id`'s CSS `transform` against `size` and updates its existing key
    /// without a layout or display-list rebuild.
    ///
    /// Returns `false` without modifying the cache if `node_id` has no key or no longer resolves
    /// to a CSS transform.
    pub fn refresh_transform_value_of(
        &mut self,
        styled_dom: &StyledDom,
        node_id: NodeId,
        size: (f32, f32),
    ) -> bool {
        if node_id.index() >= styled_dom.node_data.len()
            || !self.css_transform_keys.contains_key(&node_id)
        {
            return false;
        }
        let Some(fresh) =
            Self::css_transform_of(styled_dom, node_id, size, &self.css_matrices_built)
        else {
            return false;
        };
        self.css_transform_sizes.insert(node_id, size);
        if self.css_current_transform_values.insert(node_id, fresh) != Some(fresh) {
            self.note_value_write();
        }
        true
    }

    /// Re-evaluates `node_id`'s CSS `opacity` and updates its existing key without a layout or
    /// display-list rebuild.
    ///
    /// Returns `None` without modifying the cache if `node_id` has no key or no longer resolves
    /// to an opacity.
    pub fn refresh_opacity_value_of(
        &mut self,
        styled_dom: &StyledDom,
        node_id: NodeId,
    ) -> Option<OpacityKey> {
        if node_id.index() >= styled_dom.node_data.len() {
            return None;
        }
        let key = *self.opacity_keys.get(&node_id)?;
        let node_data = &styled_dom.node_data.as_container()[node_id];
        let state = &styled_dom.styled_nodes.as_container()[node_id].styled_node_state;
        let value = styled_dom
            .get_css_property_cache()
            .get_opacity(node_data, &node_id, state)?
            .get_property()?
            .inner
            .normalized();
        if self.current_opacity_values.insert(node_id, value) != Some(value) {
            self.note_value_write();
        }
        Some(key)
    }

    /// Computes CSS-transform change events against the cached values
    /// (read-only). `resolved_at` receives every node that has a transform
    /// now, with the size its matrix was resolved against.
    fn compute_transform_events(
        &self,
        styled_dom: &StyledDom,
        node_size: &dyn Fn(NodeId) -> Option<(f32, f32)>,
        resolved_at: &mut Vec<(NodeId, (f32, f32))>,
    ) -> Vec<GpuTransformKeyEvent> {
        let css_property_cache = styled_dom.get_css_property_cache();
        let node_states = styled_dom.styled_nodes.as_container();

        // calculate the transform values of every single node that has a non-default transform.
        //
        // Fast path: check compact cache `has_transform` bit before walking the cascade.
        let mut events = (0..styled_dom.node_data.len())
            .filter_map(|node_id| {
                let node_id = NodeId::new(node_id);
                let styled_node_state = &node_states[node_id].styled_node_state;
                // Bit-check short-circuit: only proceed if the node might have a transform.
                if styled_node_state.is_normal() {
                    if let Some(ref cc) = css_property_cache.compact_cache {
                        // Check `is_empty()` before probing hashbrown so empty maps avoid
                        // probing the static control group in wasm builds.
                        if !cc.has_transform(node_id.index())
                            && (self.css_current_transform_values.is_empty()
                                || !self.css_current_transform_values.contains_key(&node_id))
                        {
                            return None;
                        }
                    }
                }
                // Allow `None` transforms to reach `(Some(old), None) => Removed` so nodes
                // whose transform was removed have their cached `TransformKey` evicted.
                let size = node_size(node_id).unwrap_or((0.0, 0.0));
                let current_transform =
                    Self::css_transform_of(styled_dom, node_id, size, &self.css_matrices_built);

                let existing_transform = if self.css_current_transform_values.is_empty() {
                    None
                } else {
                    self.css_current_transform_values.get(&node_id)
                };

                // `resolved_at` takes the node in every arm that leaves the
                // cache holding `new`, the matrix resolved against `size`.
                match (existing_transform, current_transform) {
                    (None, None) => None, // no new transform, no old transform
                    (None, Some(new)) => {
                        resolved_at.push((node_id, size));
                        Some(GpuTransformKeyEvent::Added(
                            node_id,
                            TransformKey::unique(),
                            new,
                        ))
                    }
                    // A value that is what it was is no event: a map's 2 000
                    // labels each reported `Changed(old, old)` on every sync.
                    (Some(old), Some(new)) if *old == new => {
                        resolved_at.push((node_id, size));
                        None
                    }
                    (Some(old), Some(new)) => {
                        let key = self.css_transform_keys.get(&node_id).copied()?;
                        resolved_at.push((node_id, size));
                        Some(GpuTransformKeyEvent::Changed(node_id, key, *old, new))
                    }
                    (Some(_old), None) => Some(GpuTransformKeyEvent::Removed(
                        node_id,
                        self.css_transform_keys.get(&node_id).copied()?,
                    )),
                }
            })
            .collect::<Vec<GpuTransformKeyEvent>>();

        // Structural shrink: any cached transform key whose node no longer
        // exists in the (smaller) DOM is never visited by the loop above, so it
        // would leak on the GPU. Emit an explicit Removed for those.
        let node_count = styled_dom.node_data.len();
        for (node_id, key) in &self.css_transform_keys {
            if node_id.index() >= node_count {
                events.push(GpuTransformKeyEvent::Removed(*node_id, *key));
            }
        }

        events
    }

    /// Applies transform key changes (additions/removals) to the cache.
    fn apply_transform_events(&mut self, events: &[GpuTransformKeyEvent]) {
        // Apply CSS transform key changes; identical values do not mark the cache dirty.
        let mut wrote = false;
        for event in events {
            match &event {
                // Clear cached resolved size since events do not carry it;
                // `synchronize_with_sizes` repopulates it when known.
                GpuTransformKeyEvent::Added(node_id, key, matrix) => {
                    wrote |= self.css_transform_keys.insert(*node_id, *key) != Some(*key);
                    wrote |= self.css_current_transform_values.insert(*node_id, *matrix)
                        != Some(*matrix);
                    self.css_transform_sizes.remove(node_id);
                }
                GpuTransformKeyEvent::Changed(node_id, _key, _old_state, new_state) => {
                    wrote |= self
                        .css_current_transform_values
                        .insert(*node_id, *new_state)
                        != Some(*new_state);
                    self.css_transform_sizes.remove(node_id);
                }
                GpuTransformKeyEvent::Removed(node_id, _key) => {
                    wrote |= self.css_transform_keys.remove(node_id).is_some();
                    wrote |= self.css_current_transform_values.remove(node_id).is_some();
                    self.css_transform_sizes.remove(node_id);
                }
            }
        }
        if wrote {
            self.note_value_write();
        }
    }

    /// Computes opacity change events against the cached values (read-only).
    // an exact comparison is meant: the same opacity is no event
    #[allow(clippy::float_cmp)]
    fn compute_opacity_events(&self, styled_dom: &StyledDom) -> Vec<GpuOpacityKeyEvent> {
        let css_property_cache = styled_dom.get_css_property_cache();
        let node_data = styled_dom.node_data.as_container();
        let node_states = styled_dom.styled_nodes.as_container();

        // calculate the opacity of every single node that has a non-default opacity
        //
        // Fast path: compact cache `OPACITY_SENTINEL` skips cascade walks for default opacity.
        let mut events = (0..styled_dom.node_data.len())
            .filter_map(|node_id| {
                let node_id = NodeId::new(node_id);
                let styled_node_state = &node_states[node_id].styled_node_state;

                // Fast-path opacity read via compact cache.
                let mut compact_opacity: Option<f32> = None;
                if styled_node_state.is_normal() {
                    if let Some(ref cc) = css_property_cache.compact_cache {
                        let raw = cc.get_opacity_raw(node_id.index());
                        compact_opacity = if raw == azul_css::compact_cache::OPACITY_SENTINEL {
                            // unset → default (1.0) — bail out unless we had a prior opacity key
                            self.current_opacity_values.get(&node_id)?;
                            None
                        } else {
                            Some(f32::from(raw) / 254.0)
                        };
                    }
                }

                let node_data = &node_data[node_id];
                let current_opacity: Option<f32> = if let Some(v) = compact_opacity {
                    // Fast path: value already read from compact cache.
                    Some(v)
                } else if styled_node_state.is_normal()
                    && css_property_cache.compact_cache.is_some()
                {
                    // Fast path: sentinel — unset → default (1.0, treated as None here).
                    None
                } else {
                    css_property_cache
                        .get_opacity(node_data, &node_id, styled_node_state)?
                        .get_property()
                        .map(|p| p.inner.normalized())
                };
                let existing_opacity = self.current_opacity_values.get(&node_id);

                match (existing_opacity, current_opacity) {
                    (None, None) => None, // no new opacity, no old opacity
                    (None, Some(new)) => Some(GpuOpacityKeyEvent::Added(
                        node_id,
                        OpacityKey::unique(),
                        new,
                    )),
                    // As for a transform: the same opacity is no event.
                    (Some(old), Some(new)) if *old == new => None,
                    (Some(old), Some(new)) => Some(GpuOpacityKeyEvent::Changed(
                        node_id,
                        self.opacity_keys.get(&node_id).copied()?,
                        *old,
                        new,
                    )),
                    (Some(_old), None) => Some(GpuOpacityKeyEvent::Removed(
                        node_id,
                        self.opacity_keys.get(&node_id).copied()?,
                    )),
                }
            })
            .collect::<Vec<GpuOpacityKeyEvent>>();

        // Structural shrink: emit Removed for cached opacity keys whose node no
        // longer exists in the (smaller) DOM (never visited by the loop above).
        let node_count = styled_dom.node_data.len();
        for (node_id, key) in &self.opacity_keys {
            if node_id.index() >= node_count {
                events.push(GpuOpacityKeyEvent::Removed(*node_id, *key));
            }
        }

        events
    }

    /// Applies opacity key changes (additions/removals) to the cache.
    fn apply_opacity_events(&mut self, events: &[GpuOpacityKeyEvent]) {
        // remove / add the opacity keys accordingly
        let mut wrote = false;
        for event in events {
            match &event {
                GpuOpacityKeyEvent::Added(node_id, key, opacity) => {
                    wrote |= self.opacity_keys.insert(*node_id, *key) != Some(*key);
                    wrote |=
                        self.current_opacity_values.insert(*node_id, *opacity) != Some(*opacity);
                }
                GpuOpacityKeyEvent::Changed(node_id, _key, _old_state, new_state) => {
                    wrote |= self.current_opacity_values.insert(*node_id, *new_state)
                        != Some(*new_state);
                }
                GpuOpacityKeyEvent::Removed(node_id, _key) => {
                    wrote |= self.opacity_keys.remove(node_id).is_some();
                    wrote |= self.current_opacity_values.remove(node_id).is_some();
                }
            }
        }
        if wrote {
            self.note_value_write();
        }
    }
}

/// Represents a change to a scrollbar opacity key.
///
/// Scrollbar opacity is managed separately from CSS opacity to enable
/// independent fading animations without affecting element opacity.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum GpuScrollbarOpacityEvent {
    /// A vertical scrollbar was added to a node
    VerticalAdded(DomId, NodeId, OpacityKey, f32),
    /// A vertical scrollbar opacity was changed
    VerticalChanged(DomId, NodeId, OpacityKey, f32, f32),
    /// A vertical scrollbar was removed from a node
    VerticalRemoved(DomId, NodeId, OpacityKey),
    /// A horizontal scrollbar was added to a node
    HorizontalAdded(DomId, NodeId, OpacityKey, f32),
    /// A horizontal scrollbar opacity was changed
    HorizontalChanged(DomId, NodeId, OpacityKey, f32, f32),
    /// A horizontal scrollbar was removed from a node
    HorizontalRemoved(DomId, NodeId, OpacityKey),
}

/// Contains all GPU-related change events from a cache synchronization.
///
/// This structure groups transform, opacity, and scrollbar opacity changes together
/// for efficient batch processing when updating `WebRender`.
#[derive(Default, Debug, Clone, PartialEq, PartialOrd)]
pub struct GpuEventChanges {
    /// All transform key changes (additions, modifications, removals)
    pub transform_key_changes: Vec<GpuTransformKeyEvent>,
    /// All opacity key changes (additions, modifications, removals)
    pub opacity_key_changes: Vec<GpuOpacityKeyEvent>,
    /// All scrollbar opacity key changes (additions, modifications, removals)
    pub scrollbar_opacity_changes: Vec<GpuScrollbarOpacityEvent>,
}

impl GpuEventChanges {
    /// Creates an empty set of GPU event changes.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// Returns `true` if there are no transform, opacity, or scrollbar opacity changes.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.transform_key_changes.is_empty()
            && self.opacity_key_changes.is_empty()
            && self.scrollbar_opacity_changes.is_empty()
    }

    /// Merges another `GpuEventChanges` into this one, consuming the other.
    ///
    /// This is useful for combining changes from multiple sources.
    pub fn merge(&mut self, other: &mut Self) {
        self.transform_key_changes
            .append(&mut other.transform_key_changes);
        self.opacity_key_changes
            .append(&mut other.opacity_key_changes);
        self.scrollbar_opacity_changes
            .append(&mut other.scrollbar_opacity_changes);
    }
}

/// Represents a change to a GPU opacity key.
///
/// These events are generated when synchronizing the cache with the `StyledDom`
/// and are used to update `WebRender`'s opacity state efficiently.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub enum GpuOpacityKeyEvent {
    /// A new opacity was added to a node
    Added(NodeId, OpacityKey, f32),
    /// An existing opacity was modified (includes old and new values)
    Changed(NodeId, OpacityKey, f32, f32),
    /// An opacity was removed from a node
    Removed(NodeId, OpacityKey),
}

#[cfg(test)]
#[path = "gpu_test.rs"]
mod gpu_test;

/// Regression tests for GPU cache synchronization, channel composition, and write generations.
#[cfg(test)]
mod audit_a2_gpu_tests {
    use super::*;
    use crate::dom::Dom;

    /// `body` with `n` children: the even ones `.t` (`rotate(45deg)` about the
    /// default origin, 50% 50%), the odd ones `.o` (`opacity: 0.25`).
    fn labels(n: usize) -> StyledDom {
        let css = azul_css::parser2::new_from_str(
            ".t { transform: rotate(45deg); } .o { opacity: 0.25; }",
        )
        .0;
        let children = (0..n)
            .map(|i| {
                let class = if i % 2 == 0 { "t" } else { "o" };
                Dom::create_div().with_class(class.to_string().into())
            })
            .collect::<Vec<Dom>>();
        let mut dom = Dom::create_body().with_children(children.into());
        StyledDom::create(&mut dom, css)
    }

    /// Verifies synchronizing an unchanged DOM at the same sizes emits zero events and leaves
    /// `value_generation` unchanged, while resizing transformed nodes emits `Changed` events.
    #[test]
    fn a_sync_of_unchanged_values_reports_no_event() {
        let styled = labels(40);
        let small = |_: NodeId| Some((100.0_f32, 40.0_f32));
        let wide = |_: NodeId| Some((200.0_f32, 40.0_f32));
        let mut cache = GpuValueCache::empty();

        let first = cache.synchronize_with_sizes(&styled, &small);
        assert_eq!(first.transform_key_changes.len(), 20);
        assert_eq!(first.opacity_key_changes.len(), 20);
        assert!(first
            .transform_key_changes
            .iter()
            .all(|e| matches!(e, GpuTransformKeyEvent::Added(..))));
        let generation = cache.value_generation();

        let second = cache.synchronize_with_sizes(&styled, &small);
        assert!(
            second.transform_key_changes.is_empty(),
            "no event for a value that did not change: {:?}",
            second.transform_key_changes
        );
        assert!(
            second.opacity_key_changes.is_empty(),
            "no event for an opacity that did not change: {:?}",
            second.opacity_key_changes
        );
        assert_eq!(cache.value_generation(), generation, "nothing was written");

        let third = cache.synchronize_with_sizes(&styled, &wide);
        assert_eq!(third.transform_key_changes.len(), 20, "another origin, another matrix");
        assert!(third
            .transform_key_changes
            .iter()
            .all(|e| matches!(e, GpuTransformKeyEvent::Changed(..))));
        assert!(third.opacity_key_changes.is_empty());
        assert_ne!(cache.value_generation(), generation);
    }

    /// Verifies steady-state layout passes build each CSS matrix once during sync and reuse
    /// cached matrices in `reference_frame_at` and `refresh_transform_values` unless resized.
    #[cfg(feature = "std")]
    #[test]
    fn a_pass_that_changes_nothing_builds_each_matrix_once() {
        let styled = labels(40);
        let small = |_: NodeId| Some((100.0_f32, 40.0_f32));
        fn built(cache: &GpuValueCache) -> u64 {
            cache.css_matrices_built.get()
        }
        let mut cache = GpuValueCache::empty();

        // First pass runs before layout has computed node sizes.
        let before = built(&cache);
        let _ = cache.synchronize_with_sizes(&styled, &|_| None);
        let transformed: Vec<NodeId> = cache.css_transform_keys.keys().copied().collect();
        assert_eq!(transformed.len(), 20);
        assert_eq!(built(&cache) - before, 20, "the sync builds each matrix once");
        for node in &transformed {
            let _ = cache.reference_frame_at(&styled, *node, (100.0, 40.0));
        }
        assert_eq!(built(&cache) - before, 40, "the first list is built at sizes the sync did not know");
        assert_eq!(cache.refresh_transform_values(&styled, &small), 20);
        assert_eq!(built(&cache) - before, 60);

        // Second pass uses identical DOM and sizes.
        let before = built(&cache);
        let events = cache.synchronize_with_sizes(&styled, &small);
        assert!(events.transform_key_changes.is_empty());
        let frames: Vec<(TransformKey, ComputedTransform3D)> = transformed
            .iter()
            .map(|node| {
                cache
                    .reference_frame_at(&styled, *node, (100.0, 40.0))
                    .expect("a transformed node opens a frame")
            })
            .collect();
        assert_eq!(cache.refresh_transform_values(&styled, &small), 0);
        assert_eq!(
            built(&cache) - before,
            20,
            "one build per transformed node in a pass that changes nothing"
        );
        for (node, (key, baked)) in transformed.iter().zip(&frames) {
            assert_eq!(cache.css_transform_keys.get(node), Some(key));
            assert_eq!(
                GpuValueCache::css_transform_of(&styled, *node, (100.0, 40.0), &WorkCount::new()),
                Some(*baked),
                "the list bakes what a build gives"
            );
        }

        // The layout resizes one node: the list and the refresh build its
        // matrix at the new size, nobody else's.
        let resized = transformed[0];
        let sizes = move |node: NodeId| {
            Some(if node == resized {
                (300.0_f32, 40.0_f32)
            } else {
                (100.0, 40.0)
            })
        };
        let before = built(&cache);
        let at_new_size = cache
            .reference_frame_at(&styled, resized, (300.0, 40.0))
            .expect("a frame")
            .1;
        assert_eq!(built(&cache) - before, 1);
        assert_ne!(
            cache.css_current_transform_values.get(&resized),
            Some(&at_new_size),
            "harness: another size is another matrix (the origin is 50% 50%)"
        );
        assert_eq!(cache.refresh_transform_values(&styled, &sizes), 1);
        assert_eq!(
            cache.css_current_transform_values.get(&resized),
            Some(&at_new_size),
            "the refresh publishes the resized node's matrix"
        );
        assert_eq!(built(&cache) - before, 2);
    }

    /// Every bound transform and opacity of `cache`, by key id.
    fn bound_values(cache: &GpuValueCache) -> (HashMap<usize, ComputedTransform3D>, HashMap<usize, f32>) {
        let mut transforms = HashMap::new();
        let mut opacities = HashMap::new();
        cache.for_each_bound_value(
            DomId::ROOT_ID,
            |key, value| {
                transforms.insert(key, *value);
            },
            |key, value| {
                opacities.insert(key, value);
            },
        );
        (transforms, opacities)
    }

    fn moved(m: &ComputedTransform3D, x: f32, y: f32) -> (f32, f32) {
        let p = m
            .transform_point2d(crate::geom::LogicalPosition::new(x, y))
            .expect("an affine matrix maps every point");
        (p.x, p.y)
    }

    /// Verifies `reference_frame_of` and `for_each_bound_value` compose CSS, animation, and
    /// sticky transforms in `css.then(anim).then(sticky)` order under the primary channel key.
    #[test]
    fn a_node_is_painted_with_the_product_of_its_channels() {
        let scale = ComputedTransform3D::new_scale(2.0, 2.0, 1.0);
        let drag = ComputedTransform3D::new_translation(30.0, 10.0, 0.0);
        let stick = ComputedTransform3D::new_translation(0.0, -5.0, 0.0);
        let (all, sliding, plain) = (NodeId::new(1), NodeId::new(2), NodeId::new(3));
        let (css_key, anim_key, sticky_key) =
            (TransformKey::unique(), TransformKey::unique(), TransformKey::unique());
        let (sliding_anim_key, sliding_sticky_key, plain_key) =
            (TransformKey::unique(), TransformKey::unique(), TransformKey::unique());

        let mut cache = GpuValueCache::empty();
        // `all`: every channel.
        cache.css_transform_keys.insert(all, css_key);
        cache.css_current_transform_values.insert(all, scale);
        cache.anim_transform_keys.insert(all, anim_key);
        cache.anim_current_transform_values.insert(all, drag);
        cache.sticky_transform_keys.insert(all, sticky_key);
        cache.sticky_current_transform_values.insert(all, stick);
        // `sliding`: no CSS transform, an animation and a sticky shift.
        cache.anim_transform_keys.insert(sliding, sliding_anim_key);
        cache.anim_current_transform_values.insert(sliding, drag);
        cache.sticky_transform_keys.insert(sliding, sliding_sticky_key);
        cache.sticky_current_transform_values.insert(sliding, stick);
        // `plain`: a CSS transform alone.
        cache.css_transform_keys.insert(plain, plain_key);
        cache.css_current_transform_values.insert(plain, scale);

        let (frame_key, product) = cache.reference_frame_of(all).expect("a frame");
        assert_eq!(frame_key, css_key, "the frame keeps the key of its first channel");
        assert_eq!(
            moved(&product, 10.0, 10.0),
            (50.0, 25.0),
            "CSS, then the drag, then the sticky shift"
        );
        assert_eq!(cache.painted_transform_of(all), Some(product));

        let (frame_key, product_sliding) = cache.reference_frame_of(sliding).expect("a frame");
        assert_eq!(frame_key, sliding_anim_key);
        assert_eq!(moved(&product_sliding, 10.0, 10.0), (40.0, 15.0));

        assert_eq!(cache.reference_frame_of(plain), Some((plain_key, scale)));
        assert_eq!(cache.reference_frame_of(NodeId::new(9)), None);

        // What both renderers read by key.
        let (transforms, _) = bound_values(&cache);
        assert_eq!(
            transforms.get(&css_key.id),
            Some(&product),
            "the frame's key carries the product"
        );
        assert_eq!(transforms.get(&anim_key.id), Some(&drag), "a key no list binds: its own value");
        assert_eq!(transforms.get(&sticky_key.id), Some(&stick));
        assert_eq!(transforms.get(&sliding_anim_key.id), Some(&product_sliding));
        assert_eq!(transforms.get(&sliding_sticky_key.id), Some(&stick));
        assert_eq!(transforms.get(&plain_key.id), Some(&scale));

        // The second channel ends: the frame is the CSS matrix again, under
        // the same key (no list is rebuilt for a key that did not change).
        cache.anim_transform_keys.remove(&all);
        cache.anim_current_transform_values.remove(&all);
        cache.sticky_transform_keys.remove(&all);
        cache.sticky_current_transform_values.remove(&all);
        assert_eq!(cache.reference_frame_of(all), Some((css_key, scale)));
    }

    /// Verifies `reference_frame_at` resolves CSS transform percentages against `size` and
    /// composes them with active animation and sticky channels.
    #[test]
    fn the_list_bakes_the_product_of_the_channels() {
        let styled = labels(4);
        let size = (100.0_f32, 40.0_f32);
        let mut cache = GpuValueCache::empty();
        let _ = cache.synchronize_with_sizes(&styled, &|_| Some(size));
        let node = *cache.css_transform_keys.keys().next().expect("a transformed node");
        let css_key = cache.css_transform_keys[&node];
        let drag = ComputedTransform3D::new_translation(30.0, 10.0, 0.0);
        cache.anim_transform_keys.insert(node, TransformKey::unique());
        cache.anim_current_transform_values.insert(node, drag);

        for at in [size, (60.0_f32, 40.0_f32)] {
            let (key, baked) = cache.reference_frame_at(&styled, node, at).expect("a frame");
            assert_eq!(key, css_key);
            let (cx, cy) = (at.0 / 2.0, at.1 / 2.0);
            let (x, y) = moved(&baked, cx, cy);
            assert!(
                (x - (cx + 30.0)).abs() < 1e-3 && (y - (cy + 10.0)).abs() < 1e-3,
                "box {at:?}: the centre ({cx}, {cy}) is painted at ({x}, {y})"
            );
        }
    }

    /// Verifies `for_each_bound_value` multiplies CSS opacity and animation opacity under the
    /// animation opacity key when both are active.
    #[test]
    fn a_fading_node_keeps_its_css_opacity() {
        let (both, fading) = (NodeId::new(1), NodeId::new(2));
        let (css_key, anim_key, fading_key) =
            (OpacityKey::unique(), OpacityKey::unique(), OpacityKey::unique());
        let mut cache = GpuValueCache::empty();
        cache.opacity_keys.insert(both, css_key);
        cache.current_opacity_values.insert(both, 0.5);
        cache.anim_opacity_keys.insert(both, anim_key);
        cache.anim_current_opacity_values.insert(both, 0.4);
        cache.anim_opacity_keys.insert(fading, fading_key);
        cache.anim_current_opacity_values.insert(fading, 0.4);

        let (_, opacities) = bound_values(&cache);
        let layer = opacities[&anim_key.id];
        assert!((layer - 0.2).abs() < 1e-6, "the layer's key carries 0.5 x 0.4: {layer}");
        assert_eq!(opacities.get(&css_key.id), Some(&0.5), "the CSS key: its own value");
        assert_eq!(opacities.get(&fading_key.id), Some(&0.4), "no CSS opacity: the animation's");
    }

    const TRANSFORM_CHANNELS: [TransformChannel; 6] = [
        TransformChannel::ScrollbarVertical,
        TransformChannel::ScrollbarHorizontal,
        TransformChannel::Css,
        TransformChannel::Animation,
        TransformChannel::Sticky,
        TransformChannel::Sheen,
    ];
    const OPACITY_CHANNELS: [OpacityChannel; 3] =
        [OpacityChannel::Css, OpacityChannel::Animation, OpacityChannel::Sheen];

    /// Verifies write methods advance `value_generation` only when keys or values change and
    /// leave it unchanged on idempotent writes.
    #[test]
    fn a_write_method_moves_the_generation_exactly_when_it_changes_something() {
        let node = NodeId::new(4);
        let a = ComputedTransform3D::new_translation(1.0, 2.0, 0.0);
        let b = ComputedTransform3D::new_translation(3.0, 4.0, 0.0);
        let mut cache = GpuValueCache::empty();
        // `moved(&mut generation)`: did the generation move since the last ask?
        fn moved_since(cache: &GpuValueCache, last: &mut u64) -> bool {
            let now = cache.value_generation();
            let moved = now != *last;
            *last = now;
            moved
        }
        let mut last = cache.value_generation();

        for channel in TRANSFORM_CHANNELS {
            let key = TransformKey::unique();
            assert!(cache.set_transform(channel, node, key, a));
            assert!(moved_since(&cache, &mut last), "{channel:?}: a new key and value");
            assert!(!cache.set_transform(channel, node, key, a));
            assert!(!moved_since(&cache, &mut last), "{channel:?}: the same key and value");
            assert_eq!(cache.set_transform_value(channel, node, a), Some(a));
            assert!(!moved_since(&cache, &mut last), "{channel:?}: the same value");
            assert_eq!(cache.set_transform_value(channel, node, b), Some(a));
            assert!(moved_since(&cache, &mut last), "{channel:?}: a new value");
            assert_eq!(cache.transform_key(channel, node), Some(key));
            assert_eq!(cache.transform_value(channel, node), Some(b));
            assert!(!cache.register_transform(channel, node, TransformKey::unique(), a));
            assert_eq!(cache.transform_key(channel, node), Some(key), "a bound node keeps its key");
            assert_eq!(cache.key_transform(channel, node, b), key);
            cache.retain_transforms(channel, |_| true);
            assert!(!moved_since(&cache, &mut last), "{channel:?}: nothing registered, keyed or dropped");
            assert_eq!(cache.remove_transform(channel, node), Some(key));
            assert!(moved_since(&cache, &mut last), "{channel:?}: the node is gone");
            assert_eq!(cache.remove_transform(channel, node), None);
            assert!(!moved_since(&cache, &mut last), "{channel:?}: nothing was left to remove");
            let minted = cache.key_transform(channel, node, a);
            assert!(moved_since(&cache, &mut last), "{channel:?}: a key was minted");
            assert_eq!(cache.transform_keys_of(channel).collect::<Vec<_>>(), vec![(node, minted)]);
            assert!(cache.register_transform(channel, NodeId::new(5), key, b));
            assert!(moved_since(&cache, &mut last));
            cache.clear_transforms(channel);
            assert!(moved_since(&cache, &mut last), "{channel:?}: emptied");
            cache.clear_transforms(channel);
            assert!(!moved_since(&cache, &mut last), "{channel:?}: it was empty");
            let only_a_key = cache.ensure_transform_key(channel, node);
            assert!(moved_since(&cache, &mut last), "{channel:?}: a key without a value yet");
            assert_eq!(cache.ensure_transform_key(channel, node), only_a_key);
            assert!(!moved_since(&cache, &mut last), "{channel:?}: the node had its key");
            assert_eq!(cache.transform_value(channel, node), None);
            cache.clear_transforms(channel);
            assert!(moved_since(&cache, &mut last));
        }

        for channel in OPACITY_CHANNELS {
            let key = OpacityKey::unique();
            assert!(cache.set_opacity(channel, node, key, 0.5));
            assert!(moved_since(&cache, &mut last), "{channel:?}");
            assert!(!cache.set_opacity(channel, node, key, 0.5));
            assert_eq!(cache.set_opacity_value(channel, node, 0.5), Some(0.5));
            assert_eq!(cache.key_opacity(channel, node, 0.5), key);
            cache.retain_opacities(channel, |_| true);
            assert!(!moved_since(&cache, &mut last), "{channel:?}: the same opacity");
            assert_eq!(cache.set_opacity_value(channel, node, 0.25), Some(0.5));
            assert!(moved_since(&cache, &mut last), "{channel:?}: another opacity");
            assert_eq!(cache.opacity_key(channel, node), Some(key));
            assert_eq!(cache.opacity_value(channel, node), Some(0.25));
            assert_eq!(cache.remove_opacity(channel, node), Some(key));
            assert!(moved_since(&cache, &mut last));
            assert_eq!(cache.remove_opacity(channel, node), None);
            assert!(!moved_since(&cache, &mut last));
            let _ = cache.key_opacity(channel, node, 0.75);
            assert!(moved_since(&cache, &mut last));
            cache.clear_opacities(channel);
            assert!(moved_since(&cache, &mut last));
            let only_a_key = cache.ensure_opacity_key(channel, node);
            assert!(moved_since(&cache, &mut last), "{channel:?}: a key without a value yet");
            assert_eq!(cache.ensure_opacity_key(channel, node), only_a_key);
            assert!(!moved_since(&cache, &mut last));
            assert_eq!(cache.opacity_keys_of(channel).collect::<Vec<_>>(), vec![(node, only_a_key)]);
            assert_eq!(cache.opacity_value(channel, node), None);
            cache.clear_opacities(channel);
            assert!(moved_since(&cache, &mut last));
        }

        let dom = DomId::ROOT_ID;
        for orientation in [ScrollbarOrientation::Vertical, ScrollbarOrientation::Horizontal] {
            let key = OpacityKey::unique();
            assert!(cache.register_scrollbar_opacity(orientation, dom, node, key, 0.0));
            assert!(moved_since(&cache, &mut last), "{orientation:?}");
            assert!(!cache.register_scrollbar_opacity(orientation, dom, node, OpacityKey::unique(), 1.0));
            assert_eq!(cache.set_scrollbar_opacity_value(orientation, dom, node, 0.0), Some(0.0));
            assert!(!cache.set_scrollbar_opacity(orientation, dom, node, key, 0.0));
            assert!(!moved_since(&cache, &mut last), "{orientation:?}: a bar that did not fade");
            assert_eq!(cache.set_scrollbar_opacity_value(orientation, dom, node, 0.6), Some(0.0));
            assert!(moved_since(&cache, &mut last), "{orientation:?}: a step of the fade");
            assert_eq!(cache.scrollbar_opacity_key(orientation, dom, node), Some(key));
            assert_eq!(cache.scrollbar_opacity(orientation, dom, node), Some(0.6));
            assert_eq!(cache.remove_scrollbar_opacity(orientation, dom, node), Some(key));
            assert!(moved_since(&cache, &mut last));
            assert_eq!(cache.remove_scrollbar_opacity(orientation, dom, node), None);
            assert!(!moved_since(&cache, &mut last));
        }

        let red = azul_css::props::basic::ColorU::new(255, 0, 0, 255);
        let blue = azul_css::props::basic::ColorU::new(0, 0, 255, 255);
        let color_key = cache.key_color(node, red);
        assert!(moved_since(&cache, &mut last), "a colour key was minted");
        assert_eq!(cache.key_color(node, red), color_key);
        assert_eq!(cache.set_color_value(node, red), Some(red));
        cache.retain_colors(|_| true);
        assert!(!moved_since(&cache, &mut last), "the same colour");
        assert_eq!(cache.set_color_value(node, blue), Some(red));
        assert!(moved_since(&cache, &mut last), "a step of the fade");
        assert_eq!((cache.color_key(node), cache.color_value(node)), (Some(color_key), Some(blue)));
        assert_eq!(cache.color_keys_of().collect::<Vec<_>>(), vec![(node, color_key)]);
        assert_eq!(cache.remove_color(node), Some(color_key));
        assert!(moved_since(&cache, &mut last));
        cache.retain_colors(|_| false);
        assert!(!moved_since(&cache, &mut last));
        assert!(cache.set_sheen_light(Some((red, 0.5))));
        assert!(moved_since(&cache, &mut last));
        assert!(!cache.set_sheen_light(Some((red, 0.5))));
        assert!(!moved_since(&cache, &mut last));

        cache.clear();
        assert!(moved_since(&cache, &mut last), "a cleared cache is another set");
        assert_eq!(cache.sheen_light, None);
    }

    /// Verifies all six transform channels and three opacity channels use independent maps and
    /// are emitted by `for_each_bound_value`.
    #[test]
    fn each_channel_is_its_own_pair_of_maps_and_the_renderers_read_them() {
        let mut cache = GpuValueCache::empty();
        let mut want_transforms = HashMap::new();
        for (i, channel) in TRANSFORM_CHANNELS.into_iter().enumerate() {
            let key = TransformKey::unique();
            let value = ComputedTransform3D::new_translation(i as f32 + 1.0, 0.0, 0.0);
            cache.set_transform(channel, NodeId::new(10 + i), key, value);
            want_transforms.insert(key.id, value);
        }
        let mut want_opacities = HashMap::new();
        for (i, channel) in OPACITY_CHANNELS.into_iter().enumerate() {
            let key = OpacityKey::unique();
            let value = 0.1 * (i as f32 + 1.0);
            cache.set_opacity(channel, NodeId::new(20 + i), key, value);
            want_opacities.insert(key.id, value);
        }
        for (i, orientation) in [ScrollbarOrientation::Vertical, ScrollbarOrientation::Horizontal]
            .into_iter()
            .enumerate()
        {
            let key = OpacityKey::unique();
            let value = 0.7 + 0.1 * i as f32;
            cache.set_scrollbar_opacity(orientation, DomId::ROOT_ID, NodeId::new(30), key, value);
            want_opacities.insert(key.id, value);
        }
        let (transforms, opacities) = bound_values(&cache);
        assert_eq!(transforms, want_transforms);
        assert_eq!(opacities, want_opacities);
    }

    /// Verifies manual writes to CSS transforms invalidate `css_transform_sizes` so
    /// `reference_frame_at` re-evaluates from the cascade.
    #[test]
    fn a_css_value_written_by_hand_is_not_taken_for_the_cascades() {
        let styled = labels(4);
        let size = (100.0_f32, 40.0_f32);
        let mut cache = GpuValueCache::empty();
        let _ = cache.synchronize_with_sizes(&styled, &|_| Some(size));
        let node = *cache.css_transform_keys.keys().next().expect("a transformed node");
        let from_cascade = cache.reference_frame_at(&styled, node, size).expect("a frame").1;
        let by_hand = ComputedTransform3D::new_translation(7.0, 7.0, 0.0);
        assert_ne!(from_cascade, by_hand);

        cache.set_transform_value(TransformChannel::Css, node, by_hand);
        assert_eq!(cache.reference_frame_of(node).map(|f| f.1), Some(by_hand), "the live value");
        assert_eq!(
            cache.reference_frame_at(&styled, node, size).map(|f| f.1),
            Some(from_cascade),
            "the list's value is the cascade's"
        );
    }

    /// Counts the maps `rekey_nodes` hands over.
    #[derive(Default)]
    struct CountMaps {
        node_maps: usize,
        dom_node_maps: usize,
    }

    impl RekeyNodes for CountMaps {
        fn node_map<V>(&mut self, _map: &mut NodeMap<V>) {
            self.node_maps += 1;
        }
        fn dom_node_map<V>(&mut self, _map: &mut DomNodeMap<V>) {
            self.dom_node_maps += 1;
        }
    }

    /// Moves node 1 to node 8 in every map.
    struct OneToEight;

    impl RekeyNodes for OneToEight {
        fn node_map<V>(&mut self, map: &mut NodeMap<V>) {
            if let Some(value) = map.remove(&NodeId::new(1)) {
                map.insert(NodeId::new(8), value);
            }
        }
        fn dom_node_map<V>(&mut self, map: &mut DomNodeMap<V>) {
            if let Some(value) = map.remove(&(DomId::ROOT_ID, NodeId::new(1))) {
                map.insert((DomId::ROOT_ID, NodeId::new(8)), value);
            }
        }
    }

    /// Verifies `rekey_nodes` passes all 21 node-keyed maps (including color keys/values and
    /// `css_transform_sizes`) and all 4 `(DomId, NodeId)` scrollbar maps.
    #[test]
    fn a_rebuild_rekeys_every_map_of_the_cache() {
        let mut cache = GpuValueCache::empty();
        let mut count = CountMaps::default();
        let before = cache.value_generation();
        cache.rekey_nodes(&mut count);
        assert_eq!((count.node_maps, count.dom_node_maps), (21, 4));
        assert_ne!(cache.value_generation(), before, "renumbered nodes are another set");

        let (old, new) = (NodeId::new(1), NodeId::new(8));
        let value = ComputedTransform3D::new_translation(5.0, 6.0, 0.0);
        let red = azul_css::props::basic::ColorU::new(255, 0, 0, 255);
        let dom = DomId::ROOT_ID;
        for channel in TRANSFORM_CHANNELS {
            let _ = cache.key_transform(channel, old, value);
        }
        cache.css_transform_sizes.insert(old, (100.0, 40.0));
        for channel in OPACITY_CHANNELS {
            let _ = cache.key_opacity(channel, old, 0.5);
        }
        let _ = cache.key_color(old, red);
        for orientation in [ScrollbarOrientation::Vertical, ScrollbarOrientation::Horizontal] {
            cache.set_scrollbar_opacity(orientation, dom, old, OpacityKey::unique(), 0.5);
        }

        cache.rekey_nodes(&mut OneToEight);

        for channel in TRANSFORM_CHANNELS {
            assert!(cache.transform_key(channel, new).is_some(), "{channel:?} keys follow their node");
            assert_eq!(cache.transform_value(channel, new), Some(value), "{channel:?} values follow");
            assert_eq!(cache.transform_key(channel, old), None);
            assert_eq!(cache.transform_value(channel, old), None);
        }
        assert_eq!(cache.css_transform_sizes.get(&new), Some(&(100.0, 40.0)), "the size follows");
        assert!(!cache.css_transform_sizes.contains_key(&old));
        for channel in OPACITY_CHANNELS {
            assert!(cache.opacity_key(channel, new).is_some(), "{channel:?} keys follow their node");
            assert_eq!(cache.opacity_value(channel, new), Some(0.5));
            assert_eq!(cache.opacity_key(channel, old), None);
        }
        assert!(cache.color_key(new).is_some(), "the colour key follows its node");
        assert_eq!(cache.color_value(new), Some(red));
        assert_eq!(cache.color_key(old), None);
        for orientation in [ScrollbarOrientation::Vertical, ScrollbarOrientation::Horizontal] {
            assert!(cache.scrollbar_opacity_key(orientation, dom, new).is_some());
            assert_eq!(cache.scrollbar_opacity(orientation, dom, new), Some(0.5));
            assert_eq!(cache.scrollbar_opacity_key(orientation, dom, old), None);
        }
    }
}

/// Regression tests for [`StampedMap`] stamps and `value_generation`.
#[cfg(test)]
mod audit_a6_tests {
    use super::*;

    fn tx(x: f32) -> ComputedTransform3D {
        let mut t = ComputedTransform3D::IDENTITY;
        t.m[3][0] = x;
        t
    }

    /// Verifies [`StampedMap`] keeps its stamp on no-op writes and advances it on content
    /// changes or `DerefMut` access.
    #[test]
    fn a_transform_map_is_restamped_when_its_content_changes() {
        let (a, b) = (NodeId::new(1), NodeId::new(2));
        let mut map: StampedMap<ComputedTransform3D> = StampedMap::default();
        assert_eq!(map.stamp(), 0, "the empty map nobody wrote");

        assert_eq!(map.insert(a, tx(1.0)), None);
        let first = map.stamp();
        assert_ne!(first, 0);
        assert_eq!(map.insert(a, tx(1.0)), Some(tx(1.0)));
        assert_eq!(map.stamp(), first, "the same value again: the same content");
        assert_eq!(map.insert(a, tx(2.0)), Some(tx(1.0)));
        let second = map.stamp();
        assert_ne!(second, first, "another value");

        assert_eq!(map.remove(&b), None);
        assert_eq!(map.stamp(), second, "nothing was removed");
        map.retain(|node, _| *node == a);
        assert_eq!(map.stamp(), second, "nothing was dropped");

        // Reading does not restamp.
        assert_eq!(map.get(&a), Some(&tx(2.0)));
        assert_eq!(map.len(), 1);
        assert_eq!((&map).into_iter().count(), 1);
        assert_eq!(map.stamp(), second);

        // A clone has the content, and the stamp; they part at the first change.
        let mut copy = map.clone();
        assert_eq!(copy.stamp(), second);
        copy.entry(b).or_insert(tx(3.0));
        assert_ne!(copy.stamp(), second, "a `&mut` to the map inside: restamped");
        assert_eq!(map.stamp(), second, "the original was not written");

        assert_eq!(map.remove(&a), Some(tx(2.0)));
        let third = map.stamp();
        assert!(third != second && third != first && third != 0);
        assert!(map.is_empty());
    }

    /// Verifies `transform_stamps` tracks all six CSS/animation/sticky transform maps and
    /// ignores opacity or color writes.
    #[test]
    fn the_caches_stamps_follow_the_reference_frames() {
        let node = NodeId::new(4);
        let mut cache = GpuValueCache::default();
        assert_eq!(cache.transform_stamps(), [0; 6]);

        cache.opacity_keys.insert(node, OpacityKey::unique());
        cache.current_opacity_values.insert(node, 0.5);
        assert_eq!(cache.transform_stamps(), [0; 6], "an opacity is no frame");

        cache.anim_transform_keys.insert(node, TransformKey::unique());
        cache.anim_current_transform_values.insert(node, tx(5.0));
        let keyed = cache.transform_stamps();
        assert_eq!(cache.painted_transform_of(node), Some(tx(5.0)));
        assert_ne!(keyed, [0; 6]);

        cache.anim_current_transform_values.insert(node, tx(5.0));
        assert_eq!(cache.transform_stamps(), keyed, "the same matrix: the same frame");
        cache.anim_current_transform_values.insert(node, tx(6.0));
        let moved = cache.transform_stamps();
        assert_ne!(moved, keyed);

        // The key alone goes: the node has no frame any more, with its value still there.
        cache.anim_transform_keys.remove(&node);
        assert_eq!(cache.painted_transform_of(node), None);
        assert_ne!(cache.transform_stamps(), moved);
    }

    /// Verifies `value_generation` tracks all stamped maps, noted writes, and whole-map
    /// replacements (including restoring an earlier clone or empty map).
    #[test]
    fn the_write_generation_is_made_of_every_stamp_of_the_cache() {
        let node = NodeId::new(9);
        let mut cache = GpuValueCache::default();
        assert_eq!(cache.value_generation(), 0);

        // A direct write, as the animation code of the layout crate does.
        cache.anim_transform_keys.insert(node, TransformKey::unique());
        cache.anim_current_transform_values.insert(node, tx(1.0));
        let direct = cache.value_generation();
        assert_ne!(direct, 0, "a transform map cannot be written without the generation moving");

        // Re-writing identical keys and values leaves stamps and generation unchanged.
        let frames = cache.transform_stamps();
        let key = cache.key_transform(TransformChannel::Animation, node, tx(1.0));
        assert_eq!(cache.transform_key(TransformChannel::Animation, node), Some(key));
        assert_eq!(cache.set_transform_value(TransformChannel::Animation, node, tx(1.0)), Some(tx(1.0)));
        cache.retain_transforms(TransformChannel::Animation, |_| true);
        assert_eq!(cache.value_generation(), direct, "the same key, the same value");
        assert_eq!(cache.transform_stamps(), frames);

        // Another value through a write method: both move.
        let _ = cache.set_transform_value(TransformChannel::Animation, node, tx(2.0));
        let written = cache.value_generation();
        assert_ne!(written, direct);
        assert_ne!(cache.transform_stamps(), frames);

        // A noted write and a scrollbar thumb: the generation, not the frames.
        let frames = cache.transform_stamps();
        cache.note_value_write();
        let noted = cache.value_generation();
        assert_ne!(noted, written);
        let _ = cache.key_transform(TransformChannel::ScrollbarVertical, node, tx(3.0));
        assert_ne!(cache.value_generation(), noted);
        assert_eq!(cache.transform_stamps(), frames, "a thumb is no reference frame of the node");

        // Emptied: another generation than any it had.
        let before = cache.value_generation();
        cache.clear();
        assert!(cache.value_generation() != before && cache.value_generation() != 0);

        // A map put back to an earlier clone of itself: an older stamp, and not the newest
        // of the cache either before or after.
        let (a, b) = (NodeId::new(1), NodeId::new(2));
        cache.opacity_keys.insert(a, OpacityKey::unique());
        let earlier = cache.opacity_keys.clone();
        cache.opacity_keys.insert(b, OpacityKey::unique());
        cache.current_opacity_values.insert(a, 0.5);
        let newest = cache.current_opacity_values.stamp();
        assert!(earlier.stamp() < cache.opacity_keys.stamp() && cache.opacity_keys.stamp() < newest);
        let before = cache.value_generation();
        cache.opacity_keys = earlier;
        assert!(!cache.opacity_keys.contains_key(&b), "harness: the keys did change");
        assert_eq!(
            cache.value_stamps().into_iter().max(),
            Some(newest),
            "harness: the newest stamp is the one it was"
        );
        assert_ne!(cache.value_generation(), before, "a map put back is another generation");
        // And a map emptied by replacing it.
        let before = cache.value_generation();
        cache.opacity_keys = StampedMap::default();
        assert_ne!(cache.value_generation(), before, "a map replaced by an empty one");
    }

    /// The fields of `GpuValueCache` as its source declares them, in order: (name, type).
    /// Comment lines are skipped and a declaration ends at a comma outside every bracket, so
    /// a declaration that is wrapped over two lines is still one.
    fn cache_fields() -> alloc::vec::Vec<(alloc::string::String, alloc::string::String)> {
        let source = include_str!("gpu.rs");
        let start = source
            .find("pub struct GpuValueCache {")
            .expect("the struct is in this file");
        let body = &source[start..];
        let body = &body[..body.find("\n}\n").expect("the struct's closing brace")];
        let mut fields: alloc::vec::Vec<(alloc::string::String, alloc::string::String)> =
            alloc::vec::Vec::new();
        let mut depth = 0_i32;
        let mut current = alloc::string::String::new();
        // The first line is `pub struct GpuValueCache {`.
        for line in body.lines().skip(1) {
            let line = line.trim();
            if line.starts_with("//") || line.starts_with("#[") {
                continue;
            }
            for ch in line.chars() {
                match ch {
                    '<' | '(' | '[' => depth += 1,
                    '>' | ')' | ']' => depth -= 1,
                    _ => {}
                }
                if ch == ',' && depth == 0 {
                    let declaration = core::mem::take(&mut current);
                    let (head, ty) = declaration
                        .split_once(':')
                        .expect("a field is `name: Type`");
                    let name = head.split_whitespace().last().expect("a field has a name");
                    fields.push((name.into(), ty.trim().into()));
                } else {
                    current.push(ch);
                }
            }
            current.push(' ');
        }
        assert!(current.trim().is_empty(), "harness: an unfinished declaration: {current:?}");
        assert_eq!(depth, 0, "harness: unbalanced brackets in the struct");
        fields
    }

    /// Fields of `GpuValueCache` that do not store bound GPU values (`css_transform_sizes`,
    /// `value_generation`, and `css_matrices_built`).
    const NOT_A_BOUND_VALUE: [&str; 3] =
        ["css_transform_sizes", "value_generation", "css_matrices_built"];

    /// Parses `GpuValueCache` source to assert every bound-value field uses [`StampedMap`] or
    /// [`StampedValue`] and appears in `value_stamps`.
    #[test]
    fn every_value_field_of_the_cache_is_stamped() {
        let source = include_str!("gpu.rs");
        let list = &source[source
            .find("const fn value_stamps(&self)")
            .expect("the list of stamps is in this file")..];
        let list = &list[..list.find("\n    }\n").expect("the end of the list")];

        let fields = cache_fields();
        assert_eq!(
            fields.len(),
            28,
            "harness: 24 maps, the light, the sizes, the noted stamp, the matrices built"
        );
        let mut stamped = 0_usize;
        for (name, ty) in &fields {
            if ty.starts_with("StampedMap<") || ty.starts_with("StampedValue<") {
                assert!(
                    list.contains(&format!("self.{name}.stamp(),")),
                    "`{name}` is not in `value_stamps`: a write of it would not move the generation"
                );
                stamped += 1;
            } else {
                assert!(
                    NOT_A_BOUND_VALUE.contains(&name.as_str()),
                    "`{name}: {ty}` is not stamped: a bound value of `GpuValueCache` is a \
                     `StampedMap` or a `StampedValue` and is listed in `value_stamps`"
                );
            }
        }
        assert_eq!(stamped, 25, "24 maps and the light");
        assert_eq!(
            list.matches(".stamp(),").count(),
            stamped,
            "`value_stamps` lists each stamped field once and nothing else"
        );
        assert!(list.contains("-> [u64; 25]"));
        // The cache nobody wrote: every stamp is 0, and so is the generation.
        let cache = GpuValueCache::default();
        assert_eq!(cache.value_stamps(), [0; 25]);
        assert_eq!(cache.value_generation(), 0, "the cache nobody wrote");
    }

    /// Exercises direct `StampedMap` writes (insert, no-op insert, read, overwrite, no-op
    /// retain/remove, and effective remove) against `value_generation`.
    macro_rules! direct_writes_of {
        ($cache:ident, $walked:ident, $field:ident, $key:expr, $missing:expr, $a:expr, $b:expr) => {{
            let field = stringify!($field);
            let (key, missing, a, b) = ($key, $missing, $a, $b);
            assert!(a != b && key != missing, "harness: two values, two keys");
            $walked.push(field);

            let before = $cache.value_generation();
            assert_eq!($cache.$field.insert(key, a), None);
            let written = $cache.value_generation();
            assert_ne!(written, before, "{}: a new entry", field);

            assert_eq!($cache.$field.insert(key, a), Some(a));
            assert_eq!($cache.value_generation(), written, "{}: the same value again", field);

            // Every way the renderers, the display-list builder and the tests read a map.
            assert_eq!($cache.$field.get(&key), Some(&a));
            assert_eq!($cache.$field.get(&missing), None);
            assert_eq!($cache.$field[&key], a);
            assert!($cache.$field.contains_key(&key) && !$cache.$field.is_empty());
            assert_eq!($cache.$field.len(), 1);
            assert_eq!($cache.$field.keys().count() + $cache.$field.values().count(), 2);
            assert_eq!($cache.$field.iter().count(), 1);
            for (k, v) in &$cache.$field {
                assert_eq!((*k, *v), (key, a));
            }
            let copy = $cache.$field.clone();
            assert!(copy == $cache.$field && copy.stamp() == $cache.$field.stamp());
            assert_eq!($cache.value_generation(), written, "{}: a read", field);

            assert_eq!($cache.$field.insert(key, b), Some(a));
            let changed = $cache.value_generation();
            assert_ne!(changed, written, "{}: another value", field);

            $cache.$field.retain(|_, _| true);
            assert_eq!($cache.$field.remove(&missing), None);
            assert_eq!($cache.value_generation(), changed, "{}: nothing dropped, nothing removed", field);

            assert_eq!($cache.$field.remove(&key), Some(b));
            let removed = $cache.value_generation();
            assert_ne!(removed, changed, "{}: the entry is gone", field);
            assert_eq!($cache.$field.remove(&key), None);
            assert_eq!($cache.value_generation(), removed, "{}: it was gone already", field);

            // A `retain` that drops the entry.
            let _ = $cache.$field.insert(key, a);
            let refilled = $cache.value_generation();
            $cache.$field.retain(|_, _| false);
            assert_ne!($cache.value_generation(), refilled, "{}: retained away", field);
            assert!($cache.$field.is_empty());
        }};
    }

    /// Verifies every stamped field in `GpuValueCache` (checked against source) updates
    /// `value_generation` on direct writes only when its content changes.
    #[test]
    fn a_direct_write_of_any_value_map_moves_the_generation_exactly_when_it_changes() {
        use azul_css::props::basic::ColorU;

        let (node, other) = (NodeId::new(4), NodeId::new(5));
        let (bar, other_bar) = ((DomId::ROOT_ID, node), (DomId { inner: 7 }, node));
        let (red, blue) = (ColorU::new(255, 0, 0, 255), ColorU::new(0, 0, 255, 255));
        let mut cache = GpuValueCache::default();
        let mut walked: alloc::vec::Vec<&str> = alloc::vec::Vec::new();
        let t = TransformKey::unique;
        let o = OpacityKey::unique;

        direct_writes_of!(cache, walked, transform_keys, node, other, t(), t());
        direct_writes_of!(cache, walked, current_transform_values, node, other, tx(1.0), tx(2.0));
        direct_writes_of!(cache, walked, h_transform_keys, node, other, t(), t());
        direct_writes_of!(cache, walked, h_current_transform_values, node, other, tx(1.0), tx(2.0));
        direct_writes_of!(cache, walked, css_transform_keys, node, other, t(), t());
        direct_writes_of!(cache, walked, css_current_transform_values, node, other, tx(1.0), tx(2.0));
        direct_writes_of!(cache, walked, anim_transform_keys, node, other, t(), t());
        direct_writes_of!(cache, walked, anim_current_transform_values, node, other, tx(1.0), tx(2.0));
        direct_writes_of!(cache, walked, sticky_transform_keys, node, other, t(), t());
        direct_writes_of!(cache, walked, sticky_current_transform_values, node, other, tx(1.0), tx(2.0));
        direct_writes_of!(cache, walked, sheen_transform_keys, node, other, t(), t());
        direct_writes_of!(cache, walked, sheen_current_transform_values, node, other, tx(1.0), tx(2.0));
        direct_writes_of!(cache, walked, sheen_opacity_keys, node, other, o(), o());
        direct_writes_of!(cache, walked, sheen_current_opacity_values, node, other, 0.25_f32, 0.5_f32);
        direct_writes_of!(cache, walked, color_keys, node, other, ColorKey::unique(), ColorKey::unique());
        direct_writes_of!(cache, walked, current_color_values, node, other, red, blue);
        direct_writes_of!(cache, walked, anim_opacity_keys, node, other, o(), o());
        direct_writes_of!(cache, walked, anim_current_opacity_values, node, other, 0.25_f32, 0.5_f32);
        direct_writes_of!(cache, walked, opacity_keys, node, other, o(), o());
        direct_writes_of!(cache, walked, current_opacity_values, node, other, 0.25_f32, 0.5_f32);
        direct_writes_of!(cache, walked, scrollbar_v_opacity_keys, bar, other_bar, o(), o());
        direct_writes_of!(cache, walked, scrollbar_h_opacity_keys, bar, other_bar, o(), o());
        direct_writes_of!(cache, walked, scrollbar_v_opacity_values, bar, other_bar, 0.25_f32, 0.5_f32);
        direct_writes_of!(cache, walked, scrollbar_h_opacity_values, bar, other_bar, 0.25_f32, 0.5_f32);

        // Every map of the struct had its row.
        let maps: alloc::vec::Vec<alloc::string::String> = cache_fields()
            .into_iter()
            .filter(|(_, ty)| ty.starts_with("StampedMap<"))
            .map(|(name, _)| name)
            .collect();
        assert_eq!(maps.len(), 24);
        for name in &maps {
            assert!(walked.contains(&name.as_str()), "the map `{name}` has no row in this test");
        }
        assert_eq!(walked.len(), maps.len());

        // The sheens' light, the one bound value that is no map: the same steps.
        let before = cache.value_generation();
        assert!(cache.sheen_light.set(Some((red, 0.5))));
        let lit = cache.value_generation();
        assert_ne!(lit, before, "the light: a new value");
        assert!(!cache.sheen_light.set(Some((red, 0.5))));
        assert!(!cache.set_sheen_light(Some((red, 0.5))));
        assert_eq!(cache.value_generation(), lit, "the light: the same value again");
        assert_eq!(*cache.sheen_light, Some((red, 0.5)));
        assert!(cache.sheen_light == Some((red, 0.5)) && cache.sheen_light.is_some());
        assert_eq!(cache.sheen_light.map_or(0.0, |(_, intensity)| intensity), 0.5);
        assert_eq!(cache.value_generation(), lit, "the light: a read");
        assert!(cache.set_sheen_light(Some((blue, 0.5))));
        let relit = cache.value_generation();
        assert_ne!(relit, lit, "the light: another colour");
        assert!(cache.sheen_light.set(None));
        assert_ne!(cache.value_generation(), relit, "the light: gone");
        assert!(!cache.sheen_light.set(None));
    }

    /// Verifies `key_opacity`, `ensure_opacity_key`, and `key_color` do not restamp key maps
    /// when a node already has a key.
    #[test]
    fn keying_a_node_that_has_its_key_restamps_nothing() {
        let node = NodeId::new(2);
        let red = azul_css::props::basic::ColorU::new(255, 0, 0, 255);
        let mut cache = GpuValueCache::default();
        for channel in [OpacityChannel::Css, OpacityChannel::Animation, OpacityChannel::Sheen] {
            let key = cache.key_opacity(channel, node, 0.5);
            let keyed = cache.value_stamps();
            assert_eq!(cache.key_opacity(channel, node, 0.5), key);
            assert_eq!(cache.ensure_opacity_key(channel, node), key);
            assert_eq!(cache.value_stamps(), keyed, "{channel:?}: the key and the value it had");
            assert_eq!(cache.key_opacity(channel, node, 0.75), key);
            let faded = cache.value_stamps();
            assert_eq!(
                faded.iter().zip(&keyed).filter(|(now, then)| now != then).count(),
                1,
                "{channel:?}: the value map alone was restamped"
            );
        }
        let key = cache.key_color(node, red);
        let keyed = cache.value_stamps();
        assert_eq!(cache.key_color(node, red), key);
        assert_eq!(cache.value_stamps(), keyed, "the colour key and the colour it had");
    }
}
