//! Converts [`CssPropertyCache`] into a [`CompactLayoutCache`] for resting-state fast-path
//! layout and text lookups.

#[cfg(not(feature = "std"))]
use crate::float_math::FloatMath as _;
use alloc::vec::Vec;
use core::hash::{Hash, Hasher};

#[allow(clippy::wildcard_imports)]
use azul_css::compact_cache::*;
use azul_css::{
    css::CssPropertyValue,
    props::{
        basic::{
            font_variation::{
                StyleFontKerning, StyleFontOpticalSizing, StyleFontSynthesis, StyleFontVariantPosition,
                StyleTextRendering, StyleTextWrap,
            },
            length::SizeMetric,
        },
        layout::{
            dimensions::{LayoutHeight, LayoutWidth},
            flex::LayoutFlexBasis,
            position::LayoutZIndex,
        },
        property::CssProperty,
        style::{
            border::BorderStyle,
            text::{
                StyleTextDecorationColor, StyleTextDecorationStyle, StyleTextDecorationThickness,
                StyleTextUnderlineOffset, StyleTextUnderlinePosition,
            },
        },
    },
};

// wildcard import: this module is the consumer of the whole compact_cache codec
// (encode/decode helpers + sentinel consts); enumerating them is unmaintainable.
use crate::hash::DefaultHasher;
use crate::{
    dom::{NodeData, NodeId},
    prop_cache::CssPropertyCache,
    styled_dom::StyledNodeState,
};

impl CssPropertyCache {
    /// Builds a `CompactLayoutCache` from the current property cache state.
    ///
    /// Call after `restyle()`, `apply_ua_css()`, and `compute_inherited_values()`. Encodes
    /// layout-hot properties for the normal resting state into Tier 1/2/2b arrays (other
    /// properties fall back to `get_property_slow()`).
    ///
    /// Compares each node's `font_family_hash` against `prev_font_hashes` to populate
    /// `font_dirty_nodes` (marks all text nodes dirty when `prev_font_hashes` is empty).
    // fixed-point encoders: z-index and line-height (%×10) are range-checked
    // against the i16 sentinel threshold before the deliberate narrowing cast.
    #[allow(clippy::cast_possible_truncation)]
    #[allow(clippy::similar_names)] // domain-standard coordinate/control-point names
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive:
                                                                   // single-purpose
                                                                   // parser/builder/dispatch (one
                                                                   // branch per input variant)
    pub fn build_compact_cache(
        &self,
        node_data: &[NodeData],
        prev_font_hashes: &[u64],
    ) -> CompactLayoutCache {
        crate::styled_dom::count_compact_cache_rebuild();
        let node_count = self.node_count;
        let default_state = StyledNodeState::default();
        let mut result = CompactLayoutCache::with_capacity(node_count);

        for (i, nd) in node_data.iter().enumerate().take(node_count) {
            let node_id = NodeId::new(i);

            // Tier 1: encode enum properties into u64

            let display = self
                .get_display(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let position = self
                .get_position(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let float = self
                .get_float(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let overflow_x = self
                .get_overflow_x(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let overflow_y = self
                .get_overflow_y(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let box_sizing = self
                .get_box_sizing(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let flex_direction = self
                .get_flex_direction(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let flex_wrap = self
                .get_flex_wrap(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let justify_content = self
                .get_justify_content(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let align_items = self
                .get_align_items(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let align_content = self
                .get_align_content(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let writing_mode = self
                .get_writing_mode(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let clear = self
                .get_clear(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let font_weight = self
                .get_font_weight(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let font_style = self
                .get_font_style(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let font_stretch = self
                .get_font_stretch(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let text_align = self
                .get_text_align(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let visibility = self
                .get_visibility(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let white_space = self
                .get_white_space(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let direction = self
                .get_direction(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();
            let vertical_align = self
                .get_vertical_align(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();

            let border_collapse = self
                .get_border_collapse(nd, &node_id, &default_state)
                .and_then(|v| v.get_property().copied())
                .unwrap_or_default();

            result.tier1_enums[i] = encode_tier1(
                display,
                position,
                float,
                overflow_x,
                overflow_y,
                box_sizing,
                flex_direction,
                flex_wrap,
                justify_content,
                align_items,
                align_content,
                writing_mode,
                clear,
                font_style,
                text_align,
                visibility,
                white_space,
                direction,
                vertical_align,
                border_collapse,
            );

            // Tier 2: encode numeric dimension properties

            // Width/Height are enums: Auto | Px(PixelValue) | MinContent | MaxContent | Calc
            if let Some(val) = self.get_width(nd, &node_id, &default_state) {
                result.tier2_dims[i].width = encode_layout_width(val);
            }
            if let Some(val) = self.get_height(nd, &node_id, &default_state) {
                result.tier2_dims[i].height = encode_layout_height(val);
            }

            // Min/Max Width/Height are simple PixelValue wrappers
            if let Some(val) = self.get_min_width(nd, &node_id, &default_state) {
                result.tier2_dims[i].min_width = encode_pixel_prop(val);
            }
            if let Some(val) = self.get_max_width(nd, &node_id, &default_state) {
                result.tier2_dims[i].max_width = encode_pixel_prop(val);
            }
            if let Some(val) = self.get_min_height(nd, &node_id, &default_state) {
                result.tier2_dims[i].min_height = encode_pixel_prop(val);
            }
            if let Some(val) = self.get_max_height(nd, &node_id, &default_state) {
                result.tier2_dims[i].max_height = encode_pixel_prop(val);
            }

            // Flex basis (enum: Auto | Exact(PixelValue))
            if let Some(val) = self.get_flex_basis(nd, &node_id, &default_state) {
                result.tier2_dims[i].flex_basis = encode_flex_basis(val);
            }

            // Font size
            if let Some(val) = self.get_font_size(nd, &node_id, &default_state) {
                result.tier2_dims[i].font_size = encode_pixel_prop(val);
            }

            // Padding (i16 × 10 resolved px)
            if let Some(val) = self.get_padding_top(nd, &node_id, &default_state) {
                result.tier2_dims[i].padding_top = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_padding_right(nd, &node_id, &default_state) {
                result.tier2_dims[i].padding_right = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_padding_bottom(nd, &node_id, &default_state) {
                result.tier2_dims[i].padding_bottom = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_padding_left(nd, &node_id, &default_state) {
                result.tier2_dims[i].padding_left = encode_css_pixel_as_px_slot(val);
            }

            // Margin (i16, auto is special)
            if let Some(val) = self.get_margin_top(nd, &node_id, &default_state) {
                result.tier2_dims[i].margin_top = encode_margin_px_slot(val);
            }
            if let Some(val) = self.get_margin_right(nd, &node_id, &default_state) {
                result.tier2_dims[i].margin_right = encode_margin_px_slot(val);
            }
            if let Some(val) = self.get_margin_bottom(nd, &node_id, &default_state) {
                result.tier2_dims[i].margin_bottom = encode_margin_px_slot(val);
            }
            if let Some(val) = self.get_margin_left(nd, &node_id, &default_state) {
                result.tier2_dims[i].margin_left = encode_margin_px_slot(val);
            }

            // Border widths (i16 × 10 resolved px)
            if let Some(val) = self.get_border_top_width(nd, &node_id, &default_state) {
                result.tier2_dims[i].border_top_width = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_border_right_width(nd, &node_id, &default_state) {
                result.tier2_dims[i].border_right_width = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_border_bottom_width(nd, &node_id, &default_state) {
                result.tier2_dims[i].border_bottom_width = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_border_left_width(nd, &node_id, &default_state) {
                result.tier2_dims[i].border_left_width = encode_css_pixel_as_px_slot(val);
            }

            // Position offsets (top/right/bottom/left)
            if let Some(val) = self.get_top(nd, &node_id, &default_state) {
                result.tier2_dims[i].top = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_right(nd, &node_id, &default_state) {
                result.tier2_dims[i].right = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_bottom(nd, &node_id, &default_state) {
                result.tier2_dims[i].bottom = encode_css_pixel_as_px_slot(val);
            }
            if let Some(val) = self.get_left(nd, &node_id, &default_state) {
                result.tier2_dims[i].left = encode_css_pixel_as_px_slot(val);
            }

            // Flex grow/shrink (u16 × 100)
            if let Some(val) = self.get_flex_grow(nd, &node_id, &default_state) {
                if let Some(exact) = val.get_property() {
                    result.tier2_dims[i].flex_grow = encode_flex_u16(exact.inner.get());
                }
            }
            if let Some(val) = self.get_flex_shrink(nd, &node_id, &default_state) {
                if let Some(exact) = val.get_property() {
                    result.tier2_dims[i].flex_shrink = encode_flex_u16(exact.inner.get());
                }
            }

            // Tier 2 cold: paint-only properties

            // Z-index
            if let Some(val) = self.get_z_index(nd, &node_id, &default_state) {
                if let Some(exact) = val.get_property() {
                    match exact {
                        LayoutZIndex::Auto => result.tier2_cold[i].z_index = I16_AUTO,
                        LayoutZIndex::Integer(z) => {
                            // Range-check both lower and upper bounds before narrowing to i16 so large
                            // negative z-index values fall back to tier 3 instead of wrapping positive.
                            result.tier2_cold[i].z_index =
                                if *z >= -32768 && *z < i32::from(I16_SENTINEL_THRESHOLD) {
                                    *z as i16
                                } else {
                                    I16_SENTINEL
                                };
                        }
                    }
                }
            }

            // Border styles (packed into u16)
            {
                let bts = self
                    .get_border_top_style(nd, &node_id, &default_state)
                    .and_then(|v| v.get_property().copied())
                    .map_or_default(|v| v.inner);
                let brs = self
                    .get_border_right_style(nd, &node_id, &default_state)
                    .and_then(|v| v.get_property().copied())
                    .map_or_default(|v| v.inner);
                let bbs = self
                    .get_border_bottom_style(nd, &node_id, &default_state)
                    .and_then(|v| v.get_property().copied())
                    .map_or_default(|v| v.inner);
                let bls = self
                    .get_border_left_style(nd, &node_id, &default_state)
                    .and_then(|v| v.get_property().copied())
                    .map_or_default(|v| v.inner);
                result.tier2_cold[i].border_styles_packed =
                    encode_border_styles_packed(bts, brs, bbs, bls);
            }

            // Border colors (ColorU → u32 as 0xRRGGBBAA)
            if let Some(val) = self.get_border_top_color(nd, &node_id, &default_state) {
                if let Some(color) = val.get_property() {
                    result.tier2_cold[i].border_top_color = encode_color_u32(&color.inner);
                }
            }
            if let Some(val) = self.get_border_right_color(nd, &node_id, &default_state) {
                if let Some(color) = val.get_property() {
                    result.tier2_cold[i].border_right_color = encode_color_u32(&color.inner);
                }
            }
            if let Some(val) = self.get_border_bottom_color(nd, &node_id, &default_state) {
                if let Some(color) = val.get_property() {
                    result.tier2_cold[i].border_bottom_color = encode_color_u32(&color.inner);
                }
            }
            if let Some(val) = self.get_border_left_color(nd, &node_id, &default_state) {
                if let Some(color) = val.get_property() {
                    result.tier2_cold[i].border_left_color = encode_color_u32(&color.inner);
                }
            }

            // Border spacing (two PixelValue → i16 × 10 resolved px)
            if let Some(val) = self.get_border_spacing(nd, &node_id, &default_state) {
                if let Some(spacing) = val.get_property() {
                    result.tier2_cold[i].border_spacing_h =
                        encode_border_spacing_i16(spacing.horizontal);
                    result.tier2_cold[i].border_spacing_v =
                        encode_border_spacing_i16(spacing.vertical);
                }
            }

            // Tab size (its number, of spaces or of px, x 10 in an i16)
            if let Some(val) = self.get_tab_size(nd, &node_id, &default_state) {
                result.tier2_cold[i].tab_size = encode_tab_size_i16(val);
            }

            // Tier 2b: text properties

            // Text color (ColorU → u32 as 0xRRGGBBAA)
            if let Some(val) = self.get_text_color(nd, &node_id, &default_state) {
                if let Some(color) = val.get_property() {
                    let c = &color.inner;
                    result.tier2b_text[i].text_color = (u32::from(c.r) << 24)
                        | (u32::from(c.g) << 16)
                        | (u32::from(c.b) << 8)
                        | u32::from(c.a);
                }
            }

            // Font weight, stretch and oblique angle (1/64 steps in the padding of the slot)
            result.tier2b_text[i].font_weight = encode_font_weight_slot(font_weight);
            result.tier2b_text[i].font_stretch = encode_font_stretch_slot(font_stretch);
            result.tier2b_text[i].font_oblique = encode_font_oblique_slot(font_style);

            // Font-family (hash the whole StyleFontFamilyVec for fast comparison)
            if let Some(val) = self.get_font_family(nd, &node_id, &default_state) {
                if let Some(families) = val.get_property() {
                    let mut hasher = DefaultHasher::new();
                    families.hash(&mut hasher);
                    let h = hasher.finish();
                    let h = if h == 0 { 1 } else { h };
                    result.tier2b_text[i].font_family_hash = h;
                    result.font_hash_to_families.insert(h, families.clone());
                }
            }

            // Encode line-height: unitless numbers as factors, px/em/% against this node's
            // resolved font size, and viewport units as sentinel (cascade fallback).
            if let Some(val) = self.get_line_height(nd, &node_id, &default_state) {
                if let Some(lh) = val.get_property() {
                    let font_size_px = decode_pixel_value_u32(result.tier2_dims[i].font_size)
                        .filter(|pv| pv.metric == SizeMetric::Px)
                        .map(|pv| pv.number.get());
                    result.tier2b_text[i].line_height =
                        encode_line_height(lh, font_size_px, DEFAULT_LINE_HEIGHT_ROOT_PX);
                }
            }

            // Letter-spacing (PixelValue wrapper → `PxSlot`, thousandths of a px)
            if let Some(val) = self.get_letter_spacing(nd, &node_id, &default_state) {
                result.tier2b_text[i].letter_spacing = encode_css_pixel_as_px_slot(val);
            }

            // Word-spacing (PixelValue wrapper → `PxSlot`)
            if let Some(val) = self.get_word_spacing(nd, &node_id, &default_state) {
                result.tier2b_text[i].word_spacing = encode_css_pixel_as_px_slot(val);
            }

            // Text-indent (PixelValue wrapper → `PxSlot`)
            if let Some(val) = self.get_text_indent(nd, &node_id, &default_state) {
                result.tier2b_text[i].text_indent = encode_css_pixel_as_px_slot(val);
            }
        }

        // Per-node font dirty tracking: record nodes whose font_family_hash changed vs. prev_font_hashes.
        result.font_dirty_nodes.clear();
        for i in 0..node_count {
            let new_hash = result.tier2b_text[i].font_family_hash;
            let old_hash = prev_font_hashes.get(i).copied().unwrap_or(0);
            if new_hash != old_hash {
                result.font_dirty_nodes.push(i);
            }
        }
        // Save current hashes as prev_font_hashes for next frame comparison
        result.prev_font_hashes = result
            .tier2b_text
            .iter()
            .map(|t| t.font_family_hash)
            .collect();

        result
    }

    /// Updates a single non-inherited overridden property `prop` on `node` in the existing compact
    /// cache in place (used during layout tweens).
    ///
    /// Returns `false` without modifying the cache if a full rebuild is required (inherited
    /// property, missing cache, or out-of-range node).
    pub fn patch_compact_node_property(&mut self, node: NodeId, prop: &CssProperty) -> bool {
        if prop.get_type().is_inheritable() {
            return false;
        }
        let Some(cc) = self.compact_cache.as_mut() else {
            return false;
        };
        let i = node.index();
        let (Some(tier1), Some(dims), Some(cold), Some(text)) = (
            cc.tier1_enums.get_mut(i),
            cc.tier2_dims.get_mut(i),
            cc.tier2_cold.get_mut(i),
            cc.tier2b_text.get_mut(i),
        ) else {
            return false;
        };
        apply_css_property_to_compact(
            prop,
            tier1,
            dims,
            cold,
            text,
            &mut cc.font_hash_to_families,
        );
        cc.uses_viewport_units |= css_property_uses_viewport_units(prop);
        update_dom_declared_flags(prop, &mut cc.dom_declared_flags);
        true
    }

    /// Builds the [`CompactLayoutCache`] with CSS inheritance in a single pre-order pass.
    ///
    /// For each node: copies inheritable slots from its already-computed parent, applies UA,
    /// universal (`*`), stylesheet, inline, state, and user-override layers, and resolves relative
    /// `font-size`, `font-weight`, and `line-height`.
    pub fn build_compact_cache_with_inheritance(
        &self,
        node_data: &[NodeData],
        node_hierarchy: &[crate::styled_dom::NodeHierarchyItem],
        node_states: &[StyledNodeState],
        prev_font_hashes: &[u64],
    ) -> CompactLayoutCache {
        self.build_compact_cache_with_inheritance_debug(
            node_data,
            node_hierarchy,
            node_states,
            prev_font_hashes,
            &mut None,
        )
    }

    /// Same as `build_compact_cache_with_inheritance` but with optional debug logging.
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive:
                                                                   // single-purpose
                                                                   // parser/builder/dispatch (one
                                                                   // branch per input variant)
    pub fn build_compact_cache_with_inheritance_debug(
        &self,
        node_data: &[NodeData],
        node_hierarchy: &[crate::styled_dom::NodeHierarchyItem],
        node_states: &[StyledNodeState],
        prev_font_hashes: &[u64],
        debug_messages: &mut Option<Vec<azul_css::LayoutDebugMessage>>,
    ) -> CompactLayoutCache {
        self.build_compact_rows(
            node_data,
            node_hierarchy,
            node_states,
            prev_font_hashes,
            debug_messages,
            None,
        )
    }

    /// Incrementally updates compact cache entries for nodes marked in `only` (caller must
    /// include subtrees), preserving untouched nodes' entries and DOM-wide conservative flags.
    ///
    /// Falls back to a full rebuild if no matching-sized compact cache exists.
    #[must_use]
    pub fn rebuild_compact_rows(
        &self,
        node_data: &[NodeData],
        node_hierarchy: &[crate::styled_dom::NodeHierarchyItem],
        node_states: &[StyledNodeState],
        prev_font_hashes: &[u64],
        only: &[bool],
    ) -> CompactLayoutCache {
        self.build_compact_rows(
            node_data,
            node_hierarchy,
            node_states,
            prev_font_hashes,
            &mut None,
            Some(only),
        )
    }

    /// [`Self::build_compact_cache_with_inheritance_debug`], for every node (`only` is
    /// `None`) or for the named ones over the cache this DOM holds
    /// ([`Self::rebuild_compact_rows`]).
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive:
                                                                   // single-purpose
                                                                   // parser/builder/dispatch (one
                                                                   // branch per input variant)
    fn build_compact_rows(
        &self,
        node_data: &[NodeData],
        node_hierarchy: &[crate::styled_dom::NodeHierarchyItem],
        node_states: &[StyledNodeState],
        prev_font_hashes: &[u64],
        debug_messages: &mut Option<Vec<azul_css::LayoutDebugMessage>>,
        only: Option<&[bool]>,
    ) -> CompactLayoutCache {
        let node_count = self.node_count;
        let default_state = StyledNodeState::default();
        // The named nodes over the kept cache, when there is one for this arena.
        let kept = only.and_then(|only| {
            self.compact_cache
                .as_ref()
                .filter(|kept| kept.node_count() == node_count && only.len() == node_count)
        });
        let only = if kept.is_some() { only } else { None };
        if only.is_none() {
            crate::styled_dom::count_compact_cache_rebuild();
        }
        let mut result = match (kept, only) {
            (Some(kept), Some(only)) => {
                let mut kept = kept.clone();
                // What a named node's slots could not hold is noted again below.
                kept.px_overflow
                    .retain(|(node, _), _| !only.get(*node as usize).copied().unwrap_or(true));
                kept
            }
            _ => CompactLayoutCache::with_capacity(node_count),
        };

        // A style that only a pseudo-state gives (`:hover { outline: .. }`, `:focus`) is in no
        // resting row below, yet some box may paint it: the flag of the outline says so for every
        // declaration of the cascade, whatever its state.
        if only.is_none() {
            for node in 0..self.css_props.len() {
                for declared in self.css_props.get_slice(node) {
                    if declared.prop_type == azul_css::props::property::CssPropertyType::OutlineStyle {
                        update_dom_declared_flags(&declared.property, &mut result.dom_declared_flags);
                    }
                }
            }
        }

        // Encode `inherited_from_host` once so a hosted DOM root (e.g. a VirtualView) inherits
        // slots and relative font-size/weight baselines from its host; `None` for root documents.
        let host_parent = (!self.inherited_from_host.is_empty()).then(|| {
            let mut tier1: u64 = 0;
            let mut dims = CompactNodeProps::default();
            let mut cold = CompactNodePropsCold::default();
            let mut text = CompactTextProps::default();
            for (_, value) in &self.inherited_from_host {
                apply_css_property_to_compact(
                    &value.property,
                    &mut tier1,
                    &mut dims,
                    &mut cold,
                    &mut text,
                    &mut result.font_hash_to_families,
                );
                // A rare text property the host hands down is as present in
                // this DOM as one it declares (the readers skip the cascade
                // walk for a type no node has).
                update_dom_declared_flags(&value.property, &mut result.dom_declared_flags);
            }
            (tier1, dims, cold, text)
        });
        let root_parent_font_px = host_parent
            .as_ref()
            .and_then(|(_, dims, _, _)| decode_pixel_value_u32(dims.font_size))
            .filter(|pv| pv.metric == SizeMetric::Px)
            .map_or(16.0, |pv| pv.number.get());
        let root_parent_weight = host_parent.as_ref().map(|(_, _, _, text)| text.font_weight);

        // Pre-encode global CSS properties (from `*` rules) into compact form.
        // These are applied as baseline for every node before inheritance.
        let mut global_tier1: u64 = 0;
        let mut global_dims = CompactNodeProps::default();
        let mut global_cold = CompactNodePropsCold::default();
        let mut global_text = CompactTextProps::default();
        let has_global = !self.global_css_props.is_empty();

        if has_global {
            use azul_css::props::property::CssProperty;

            for prop in &self.global_css_props {
                result.uses_viewport_units |= css_property_uses_viewport_units(prop);
                // Apply each global property to the pre-encoded compact values
                macro_rules! global_tier1_enum {
                    ($variant:ident, $shift:ident, $mask:ident, $encoder:ident) => {
                        if let CssProperty::$variant(v) = prop {
                            if let Some(exact) = v.get_property() {
                                let encoded = u64::from($encoder(*exact));
                                let shifted_mask = $mask << $shift;
                                global_tier1 =
                                    (global_tier1 & !shifted_mask) | ((encoded & $mask) << $shift);
                            }
                        }
                    };
                }

                global_tier1_enum!(Display, DISPLAY_SHIFT, DISPLAY_MASK, layout_display_to_u8);
                global_tier1_enum!(
                    Position,
                    POSITION_SHIFT,
                    POSITION_MASK,
                    layout_position_to_u8
                );
                global_tier1_enum!(Float, FLOAT_SHIFT, FLOAT_MASK, layout_float_to_u8);
                global_tier1_enum!(
                    OverflowX,
                    OVERFLOW_X_SHIFT,
                    OVERFLOW_MASK,
                    layout_overflow_to_u8
                );
                global_tier1_enum!(
                    OverflowY,
                    OVERFLOW_Y_SHIFT,
                    OVERFLOW_MASK,
                    layout_overflow_to_u8
                );
                global_tier1_enum!(
                    BoxSizing,
                    BOX_SIZING_SHIFT,
                    BOX_SIZING_MASK,
                    layout_box_sizing_to_u8
                );
                global_tier1_enum!(
                    FlexDirection,
                    FLEX_DIRECTION_SHIFT,
                    FLEX_DIR_MASK,
                    layout_flex_direction_to_u8
                );
                global_tier1_enum!(
                    FlexWrap,
                    FLEX_WRAP_SHIFT,
                    FLEX_WRAP_MASK,
                    layout_flex_wrap_to_u8
                );
                global_tier1_enum!(
                    JustifyContent,
                    JUSTIFY_CONTENT_SHIFT,
                    JUSTIFY_MASK,
                    layout_justify_content_to_u8
                );
                global_tier1_enum!(
                    AlignItems,
                    ALIGN_ITEMS_SHIFT,
                    ALIGN_MASK,
                    layout_align_items_to_u8
                );
                global_tier1_enum!(
                    AlignContent,
                    ALIGN_CONTENT_SHIFT,
                    ALIGN_MASK,
                    layout_align_content_to_u8
                );
                global_tier1_enum!(Clear, CLEAR_SHIFT, CLEAR_MASK, layout_clear_to_u8);
                global_tier1_enum!(
                    Visibility,
                    VISIBILITY_SHIFT,
                    VISIBILITY_MASK,
                    style_visibility_to_u8
                );
                global_tier1_enum!(
                    WritingMode,
                    WRITING_MODE_SHIFT,
                    WRITING_MODE_MASK,
                    layout_writing_mode_to_u8
                );
                global_tier1_enum!(
                    FontStyle,
                    FONT_STYLE_SHIFT,
                    FONT_STYLE_MASK,
                    style_font_style_to_u8
                );
                global_tier1_enum!(
                    TextAlign,
                    TEXT_ALIGN_SHIFT,
                    TEXT_ALIGN_MASK,
                    style_text_align_to_u8
                );
                global_tier1_enum!(
                    WhiteSpace,
                    WHITE_SPACE_SHIFT,
                    WHITE_SPACE_MASK,
                    style_white_space_to_u8
                );
                global_tier1_enum!(
                    Direction,
                    DIRECTION_SHIFT,
                    DIRECTION_MASK,
                    style_direction_to_u8
                );
                global_tier1_enum!(
                    VerticalAlign,
                    VERTICAL_ALIGN_SHIFT,
                    VERTICAL_ALIGN_MASK,
                    style_vertical_align_to_u8
                );
                global_tier1_enum!(
                    BorderCollapse,
                    BORDER_COLLAPSE_SHIFT,
                    BORDER_COLLAPSE_MASK,
                    border_collapse_to_u8
                );

                // Tier 2 dims
                match prop {
                    CssProperty::PaddingTop(v) => {
                        global_dims.padding_top = encode_css_pixel_as_px_slot(v);
                    }
                    CssProperty::PaddingRight(v) => {
                        global_dims.padding_right = encode_css_pixel_as_px_slot(v);
                    }
                    CssProperty::PaddingBottom(v) => {
                        global_dims.padding_bottom = encode_css_pixel_as_px_slot(v);
                    }
                    CssProperty::PaddingLeft(v) => {
                        global_dims.padding_left = encode_css_pixel_as_px_slot(v);
                    }
                    CssProperty::MarginTop(v) => {
                        global_dims.margin_top = encode_margin_px_slot(v);
                    }
                    CssProperty::MarginRight(v) => {
                        global_dims.margin_right = encode_margin_px_slot(v);
                    }
                    CssProperty::MarginBottom(v) => {
                        global_dims.margin_bottom = encode_margin_px_slot(v);
                    }
                    CssProperty::MarginLeft(v) => {
                        global_dims.margin_left = encode_margin_px_slot(v);
                    }
                    CssProperty::Width(v) => {
                        global_dims.width = encode_layout_width(v);
                    }
                    CssProperty::Height(v) => {
                        global_dims.height = encode_layout_height(v);
                    }
                    CssProperty::FontSize(v) => {
                        global_dims.font_size = encode_pixel_prop(v);
                    }
                    CssProperty::BorderTopWidth(v) => {
                        global_dims.border_top_width = encode_css_pixel_as_px_slot(v);
                    }
                    CssProperty::BorderRightWidth(v) => {
                        global_dims.border_right_width = encode_css_pixel_as_px_slot(v);
                    }
                    CssProperty::BorderBottomWidth(v) => {
                        global_dims.border_bottom_width = encode_css_pixel_as_px_slot(v);
                    }
                    CssProperty::BorderLeftWidth(v) => {
                        global_dims.border_left_width = encode_css_pixel_as_px_slot(v);
                    }
                    _ => {}
                }
            }

            if global_tier1 != 0 {
                global_tier1 |= TIER1_POPULATED_BIT;
            }
        }

        // Helper: push debug message if debug_messages is Some
        macro_rules! cascade_debug {
            ($($arg:tt)*) => {
                if let Some(ref mut msgs) = debug_messages {
                    msgs.push(azul_css::LayoutDebugMessage::css_getter(format!($($arg)*)));
                }
            };
        }

        // A node's inline declarations in cascade order (theme rank, then
        // source order), refilled per node: Step 4 applies them in turn.
        let mut inline_in_order = Vec::new();
        let dyn_ctx = self.dynamic_context.as_deref();
        let no_context_theme = dyn_ctx.is_none().then(crate::app_theme::current_theme);
        let rank = |conds: &[azul_css::dynamic_selector::DynamicSelector]| {
            crate::prop_cache::rank_of(dyn_ctx, no_context_theme.as_ref(), conds)
        };

        for i in 0..node_count {
            if let Some(only) = only {
                if !only[i] {
                    continue;
                }
                // A named node starts from the slots a new cache has.
                result.tier1_enums[i] = 0;
                result.tier2_dims[i] = CompactNodeProps::default();
                result.tier2_cold[i] = CompactNodePropsCold::default();
                result.tier2b_text[i] = CompactTextProps::default();
            }
            let node_id = NodeId::new(i);
            let nd = &node_data[i];
            // This node's own winning `line-height`, re-encoded once its font
            // size is resolved (below).
            let mut own_line_height = None;

            // Step 0: Apply UA CSS defaults first (lowest priority).
            // Then global `*` rules override UA (higher priority).
            // Then per-node CSS (Step 3) overrides both.
            //
            // CSS cascade priority: UA < author `*` < author specific < inline

            // Step 1: Inherit only inheritable properties from the parent's already-computed
            // compact slots; non-inheritable fields stay at CSS initial values until Steps 2-3.
            let parent_id = node_hierarchy[i].parent_id();
            if let Some(pid) = parent_id {
                let pi = pid.index();

                // Guard the pre-order invariant (`pi < i`): assert in debug builds and skip
                // inheritance on out-of-bounds or forward parent references in release builds.
                debug_assert!(
                    pi < i,
                    "compact cascade: non-pre-order arena — node {i}'s parent {pi} is not stored \
                     before it; inheritance would read default values",
                );
                if pi < i {
                    // Copy only inheritable tier1 fields from parent
                    result.tier1_enums[i] = result.tier1_enums[pi] & INHERITABLE_TIER1_MASK;

                    // Inheritable tier2: font_size
                    result.tier2_dims[i].font_size = result.tier2_dims[pi].font_size;

                    // Inheritable tier2_cold: border_spacing, tab_size
                    result.tier2_cold[i].border_spacing_h = result.tier2_cold[pi].border_spacing_h;
                    result.tier2_cold[i].border_spacing_v = result.tier2_cold[pi].border_spacing_v;
                    result.tier2_cold[i].tab_size = result.tier2_cold[pi].tab_size;
                    // `cursor` is inheritable per spec - a `cursor: pointer`
                    // on a button has to reach the text inside it.
                    result.tier2_cold[i].cursor = result.tier2_cold[pi].cursor;

                    // Inheritable tier2b: all text properties
                    result.tier2b_text[i] = result.tier2b_text[pi];
                }
            } else if let Some((tier1, dims, cold, text)) = host_parent.as_ref() {
                // Hosted DOM roots inherit the same inheritable slots from their host.
                result.tier1_enums[i] = *tier1 & INHERITABLE_TIER1_MASK;
                result.tier2_dims[i].font_size = dims.font_size;
                result.tier2_cold[i].border_spacing_h = cold.border_spacing_h;
                result.tier2_cold[i].border_spacing_v = cold.border_spacing_v;
                result.tier2_cold[i].tab_size = cold.tab_size;
                result.tier2_cold[i].cursor = cold.cursor;
                result.tier2b_text[i] = *text;
            }

            {
                let d = &result.tier2_dims[i];
                cascade_debug!(
                    "node[{}] {:?} after-inherit: pt={} pb={} pl={} pr={} mt={} mb={} ml={} mr={} \
                     w={} h={}",
                    i,
                    nd.node_type,
                    d.padding_top,
                    d.padding_bottom,
                    d.padding_left,
                    d.padding_right,
                    d.margin_top,
                    d.margin_bottom,
                    d.margin_left,
                    d.margin_right,
                    d.width,
                    d.height
                );
            }

            // Step 2: Apply themed UA CSS defaults (lowest priority) via the shared `ua_css`
            // table so the compact fast path and slow cascade agree.
            apply_ua_css_to_compact(
                nd,
                i,
                &self.inherited_from_host,
                self.dynamic_context.as_deref(),
                &mut result.tier1_enums[i],
                &mut result.tier2_dims[i],
                &mut result.tier2_cold[i],
                &mut result.tier2b_text[i],
                &mut result.font_hash_to_families,
                &mut result.dom_declared_flags,
            );

            {
                let d = &result.tier2_dims[i];
                cascade_debug!(
                    "node[{}] {:?} after-UA: pt={} pb={} pl={} pr={} mt={} mb={} ml={} mr={}",
                    i,
                    nd.node_type,
                    d.padding_top,
                    d.padding_bottom,
                    d.padding_left,
                    d.padding_right,
                    d.margin_top,
                    d.margin_bottom,
                    d.margin_left,
                    d.margin_right
                );
            }

            // Step 2.5: Apply global `*` rules to elements only (`star_selects` excludes Text and
            // pseudo-element nodes so they keep inherited properties), overriding only declared fields.
            if crate::prop_cache::star_selects(nd) {
                for prop in &self.global_css_props {
                    // (flag already accumulated in the has_global pre-pass)
                    let Some(prop) = compact_value(
                        self,
                        i,
                        prop,
                        &mut result.tier1_enums[i],
                        &mut result.tier2_dims[i],
                        &mut result.tier2_cold[i],
                        &mut result.tier2b_text[i],
                        &mut own_line_height,
                    ) else {
                        continue;
                    };
                    apply_css_property_to_compact(
                        prop,
                        &mut result.tier1_enums[i],
                        &mut result.tier2_dims[i],
                        &mut result.tier2_cold[i],
                        &mut result.tier2b_text[i],
                        &mut result.font_hash_to_families,
                    );
                    update_dom_declared_flags(prop, &mut result.dom_declared_flags);
                    note_line_height(prop, &mut own_line_height);
                }
            }

            {
                let d = &result.tier2_dims[i];
                cascade_debug!(
                    "node[{}] {:?} after-global-star: pt={} pb={} pl={} pr={} mt={} mb={} ml={} \
                     mr={}",
                    i,
                    nd.node_type,
                    d.padding_top,
                    d.padding_bottom,
                    d.padding_left,
                    d.padding_right,
                    d.margin_top,
                    d.margin_bottom,
                    d.margin_left,
                    d.margin_right
                );
                let n_props = self.css_props.get_slice(i).len();
                let n_inline = self.inline_properties(nd, i).count();
                cascade_debug!(
                    "node[{}] css_props={} entries, inline={} entries",
                    i,
                    n_props,
                    n_inline
                );
                for prop in self.css_props.get_slice(i) {
                    cascade_debug!(
                        "node[{}]   css_prop: state={:?} type={:?}",
                        i,
                        prop.state,
                        prop.prop_type
                    );
                }
            }

            // Step 3: Apply this node's CSS properties directly to compact values.
            // Per-node author CSS has higher specificity than global `*`.

            // Scan css_props (stylesheet rules, sorted by (state, prop_type))
            // Typically 5-15 entries per node. Only Normal state matters for layout.
            for prop in self.css_props.get_slice(i) {
                if prop.state != azul_css::dynamic_selector::PseudoStateType::Normal {
                    continue;
                }
                let Some(prop) = compact_value(
                    self,
                    i,
                    &prop.property,
                    &mut result.tier1_enums[i],
                    &mut result.tier2_dims[i],
                    &mut result.tier2_cold[i],
                    &mut result.tier2b_text[i],
                    &mut own_line_height,
                ) else {
                    continue;
                };
                result.uses_viewport_units |= css_property_uses_viewport_units(prop);
                apply_css_property_to_compact(
                    prop,
                    &mut result.tier1_enums[i],
                    &mut result.tier2_dims[i],
                    &mut result.tier2_cold[i],
                    &mut result.tier2b_text[i],
                    &mut result.font_hash_to_families,
                );
                update_dom_declared_flags(prop, &mut result.dom_declared_flags);
                note_line_height(prop, &mut own_line_height);
            }

            {
                let d = &result.tier2_dims[i];
                cascade_debug!(
                    "node[{}] {:?} after-css-props: pt={} pb={} pl={} pr={} mt={} mb={} ml={} \
                     mr={}",
                    i,
                    nd.node_type,
                    d.padding_top,
                    d.padding_bottom,
                    d.padding_left,
                    d.padding_right,
                    d.margin_top,
                    d.margin_bottom,
                    d.margin_left,
                    d.margin_right
                );
            }

            // Scan resolved inline CSS (`var()` substituted) in cascade order (theme rank, then source
            // order) matching `azul_css::css::winning_inline_in` so inline rules override stylesheets.
            azul_css::css::inline_in_cascade_order(
                self.inline_properties(nd, i),
                rank,
                &mut inline_in_order,
            );
            for &(prop, conds) in &inline_in_order {
                // Apply only when conditions hold for the resting state (Normal pseudo-state plus
                // dynamic `@media`/theme/OS evaluation matching `get_property_slow`), and record
                // non-pseudo conditions so context changes trigger a rebuild.
                let is_normal = conds.as_slice().is_empty()
                    || conds.as_slice().iter().all(|c| match c {
                        azul_css::dynamic_selector::DynamicSelector::PseudoState(s) => {
                            *s == azul_css::dynamic_selector::PseudoStateType::Normal
                        }
                        non_pseudo => {
                            result.has_dynamic_conditions = true;
                            result.inline_viewport_shape |=
                                azul_css::dynamic_selector::depends_on_viewport_shape(
                                    core::slice::from_ref(non_pseudo),
                                );
                            // Harvest the thresholds this condition can flip
                            // at — the resize decision regenerates when the
                            // window crosses one (dedup/sort happens once,
                            // after the node loop).
                            {
                                let mut w = Vec::new();
                                let mut h = Vec::new();
                                azul_css::dynamic_selector::collect_viewport_thresholds(
                                    core::slice::from_ref(non_pseudo),
                                    &mut w,
                                    &mut h,
                                );
                                result
                                    .inline_viewport_w
                                    .extend(w.into_iter().map(f32::to_bits));
                                result
                                    .inline_viewport_h
                                    .extend(h.into_iter().map(f32::to_bits));
                            }
                            crate::prop_cache::condition_holds(
                                self.dynamic_context.as_deref(),
                                no_context_theme.as_ref(),
                                non_pseudo,
                            )
                        }
                    });
                if !is_normal {
                    continue;
                }
                let Some(prop) = compact_value(
                    self,
                    i,
                    prop,
                    &mut result.tier1_enums[i],
                    &mut result.tier2_dims[i],
                    &mut result.tier2_cold[i],
                    &mut result.tier2b_text[i],
                    &mut own_line_height,
                ) else {
                    continue;
                };
                result.uses_viewport_units |= css_property_uses_viewport_units(prop);
                // Dispatch layout-critical properties via direct `if let` discriminant comparisons
                // (avoiding a large jump table that remill mis-lifts); remaining props use the full matcher.
                if let CssProperty::Width(v) = prop {
                    result.tier2_dims[i].width = encode_layout_width(v);
                } else if let CssProperty::Height(v) = prop {
                    result.tier2_dims[i].height = encode_layout_height(v);
                } else if let CssProperty::FlexGrow(v) = prop {
                    if let Some(e) = v.get_property() {
                        result.tier2_dims[i].flex_grow = encode_flex_u16(e.inner.get());
                    }
                } else if let CssProperty::Display(v) = prop {
                    if let Some(e) = v.get_property() {
                        let enc = u64::from(layout_display_to_u8(*e));
                        let m = DISPLAY_MASK;
                        let s = DISPLAY_SHIFT;
                        result.tier1_enums[i] =
                            (result.tier1_enums[i] & !(m << s)) | ((enc & m) << s);
                    }
                } else {
                    apply_css_property_to_compact(
                        prop,
                        &mut result.tier1_enums[i],
                        &mut result.tier2_dims[i],
                        &mut result.tier2_cold[i],
                        &mut result.tier2b_text[i],
                        &mut result.font_hash_to_families,
                    );
                }
                update_dom_declared_flags(prop, &mut result.dom_declared_flags);
                note_line_height(prop, &mut own_line_height);
            }

            // Step 4a: apply active-state inherited properties (`state_inherited_values`) so
            // descendants inherit active styles such as `:hover` color.
            if let Some(state) = node_states.get(i) {
                for state_prop in self.state_inherited_values(nd, i, state) {
                    let Some(prop) = compact_value(
                        self,
                        i,
                        &state_prop,
                        &mut result.tier1_enums[i],
                        &mut result.tier2_dims[i],
                        &mut result.tier2_cold[i],
                        &mut result.tier2b_text[i],
                        &mut own_line_height,
                    ) else {
                        continue;
                    };
                    apply_css_property_to_compact(
                        prop,
                        &mut result.tier1_enums[i],
                        &mut result.tier2_dims[i],
                        &mut result.tier2_cold[i],
                        &mut result.tier2b_text[i],
                        &mut result.font_hash_to_families,
                    );
                    update_dom_declared_flags(prop, &mut result.dom_declared_flags);
                    note_line_height(prop, &mut own_line_height);
                }
            }

            // Step 4b: apply runtime `user_overridden_properties` last (highest precedence in the
            // resolver) using the same direct `if let` dispatch so rebuilt caches keep patched values.
            if let Some(user_props) = self.user_overridden_properties.get(i) {
                for (_, prop) in user_props {
                    let Some(prop) = compact_value(
                        self,
                        i,
                        prop,
                        &mut result.tier1_enums[i],
                        &mut result.tier2_dims[i],
                        &mut result.tier2_cold[i],
                        &mut result.tier2b_text[i],
                        &mut own_line_height,
                    ) else {
                        continue;
                    };
                    result.uses_viewport_units |= css_property_uses_viewport_units(prop);
                    if let CssProperty::Width(v) = prop {
                        result.tier2_dims[i].width = encode_layout_width(v);
                    } else if let CssProperty::Height(v) = prop {
                        result.tier2_dims[i].height = encode_layout_height(v);
                    } else if let CssProperty::FlexGrow(v) = prop {
                        if let Some(e) = v.get_property() {
                            result.tier2_dims[i].flex_grow = encode_flex_u16(e.inner.get());
                        }
                    } else if let CssProperty::Display(v) = prop {
                        if let Some(e) = v.get_property() {
                            let enc = u64::from(layout_display_to_u8(*e));
                            let m = DISPLAY_MASK;
                            let s = DISPLAY_SHIFT;
                            result.tier1_enums[i] =
                                (result.tier1_enums[i] & !(m << s)) | ((enc & m) << s);
                        }
                    } else {
                        apply_css_property_to_compact(
                            prop,
                            &mut result.tier1_enums[i],
                            &mut result.tier2_dims[i],
                            &mut result.tier2_cold[i],
                            &mut result.tier2b_text[i],
                            &mut result.font_hash_to_families,
                        );
                    }
                    update_dom_declared_flags(prop, &mut result.dom_declared_flags);
                    note_line_height(prop, &mut own_line_height);
                }
            }

            // Resolve relative `font-size` units (`em`, `%`, `rem`, etc.) to computed `px`
            // against the already-resolved parent (or host size for a hosted root).
            resolve_font_size_to_px_against(
                &mut result.tier2_dims,
                i,
                parent_id,
                root_parent_font_px,
            );

            // Resolve `bolder` / `lighter` against the parent's weight so descendants inherit the
            // numeric weight rather than the relative keyword.
            resolve_relative_font_weight(
                &mut result.tier2b_text,
                i,
                parent_id,
                root_parent_weight,
            );

            // Resolve `em`/`%` `line-height` against this node's computed font size (and `rem` against
            // root) so descendants inherit the resolved length rather than the relative factor.
            if let Some(lh) = own_line_height {
                result.tier2b_text[i].line_height = encode_line_height(
                    &lh,
                    Some(compact_font_size_px(&result.tier2_dims[i])),
                    compact_font_size_px(&result.tier2_dims[0]),
                );
            }

            // A px slot that could not hold its length (beyond the i16
            // range, or not px) keeps the length beside the slots.
            note_px_overflow(
                self,
                nd,
                node_id,
                &default_state,
                &result.tier2_dims[i],
                &mut result.px_overflow,
            );

            // Set populated bit
            if result.tier1_enums[i] != 0 {
                result.tier1_enums[i] |= TIER1_POPULATED_BIT;
            }
        }

        // Font dirty tracking.
        // When prev_font_hashes is empty (first build for this DOM), mark ALL
        // text nodes dirty to force font resolution. Without this, a DOM with
        // no explicit font-family (all hashes 0) would compare 0==0 and skip
        // resolution, even though font-weight/font-style may differ from the
        // cached chains of a previous DOM.
        result.font_dirty_nodes.clear();
        let first_build = prev_font_hashes.is_empty();
        for i in 0..node_count {
            let new_hash = result.tier2b_text[i].font_family_hash;
            let old_hash = prev_font_hashes.get(i).copied().unwrap_or(0);
            if first_build || new_hash != old_hash {
                result.font_dirty_nodes.push(i);
            }
        }
        result.prev_font_hashes = result
            .tier2b_text
            .iter()
            .map(|t| t.font_family_hash)
            .collect();

        // Normalize the harvested viewport thresholds once (pushed raw per
        // node above): sorted + deduped by bit pattern.
        result.inline_viewport_w.sort_unstable();
        result.inline_viewport_w.dedup();
        result.inline_viewport_h.sort_unstable();
        result.inline_viewport_h.dedup();

        result
    }
}

// Compact cache builder helpers

/// Populates `out` (`CompactLayoutCache::px_overflow`) once per sentinel px slot in `dims`
/// with the resting cascade length, avoiding repeated cascade lookups on read.
fn note_px_overflow(
    cache: &CssPropertyCache,
    node_data: &NodeData,
    node_id: NodeId,
    rest: &StyledNodeState,
    dims: &CompactNodeProps,
    out: &mut alloc::collections::BTreeMap<
        (u32, azul_css::props::property::CssPropertyType),
        azul_css::props::basic::pixel::PixelValue,
    >,
) {
    use azul_css::props::property::CssPropertyType as T;

    let Ok(node) = u32::try_from(node_id.index()) else {
        return;
    };
    macro_rules! slot {
        ($field:ident, $ty:ident, $getter:ident) => {
            if dims.$field == PX_SLOT_SENTINEL {
                let length = cache
                    .$getter(node_data, &node_id, rest)
                    .and_then(|value| value.get_property().copied());
                if let Some(length) = length {
                    out.insert((node, T::$ty), length.inner);
                }
            }
        };
    }
    slot!(top, Top, get_top);
    slot!(right, Right, get_right);
    slot!(bottom, Bottom, get_bottom);
    slot!(left, Left, get_left);
    slot!(margin_top, MarginTop, get_margin_top);
    slot!(margin_right, MarginRight, get_margin_right);
    slot!(margin_bottom, MarginBottom, get_margin_bottom);
    slot!(margin_left, MarginLeft, get_margin_left);
    slot!(padding_top, PaddingTop, get_padding_top);
    slot!(padding_right, PaddingRight, get_padding_right);
    slot!(padding_bottom, PaddingBottom, get_padding_bottom);
    slot!(padding_left, PaddingLeft, get_padding_left);
    slot!(border_top_width, BorderTopWidth, get_border_top_width);
    slot!(border_right_width, BorderRightWidth, get_border_right_width);
    slot!(border_bottom_width, BorderBottomWidth, get_border_bottom_width);
    slot!(border_left_width, BorderLeftWidth, get_border_left_width);
}

/// Bitmask of tier-1 slots copied from the parent during inheritance.
///
/// Must match `CssPropertyType::is_inheritable` for every tier-1 slot (verified by
/// `every_inheritable_tier1_property_is_actually_inherited`) so the compact and slow cascade
/// paths agree.
pub const INHERITABLE_TIER1_MASK: u64 = (FONT_STYLE_MASK << FONT_STYLE_SHIFT)
    | (TEXT_ALIGN_MASK << TEXT_ALIGN_SHIFT)
    | (VISIBILITY_MASK << VISIBILITY_SHIFT)
    | (WHITE_SPACE_MASK << WHITE_SPACE_SHIFT)
    | (DIRECTION_MASK << DIRECTION_SHIFT)
    | (BORDER_COLLAPSE_MASK << BORDER_COLLAPSE_SHIFT)
    // `writing-mode` is inheritable per CSS; required for compact/slow path parity.
    | (WRITING_MODE_MASK << WRITING_MODE_SHIFT);

#[allow(clippy::too_many_arguments)] // the node, its place, its five compact slots and the DOM's flags
fn apply_ua_css_to_compact(
    node: &NodeData,
    node_index: usize,
    inherited_from_host: &[(
        azul_css::props::property::CssPropertyType,
        crate::prop_cache::CssPropertyWithOrigin,
    )],
    ctx: Option<&azul_css::dynamic_selector::DynamicSelectorContext>,
    tier1: &mut u64,
    dims: &mut CompactNodeProps,
    cold: &mut CompactNodePropsCold,
    text: &mut CompactTextProps,
    font_hash_map: &mut alloc::collections::BTreeMap<
        u64,
        azul_css::props::basic::font::StyleFontFamilyVec,
    >,
    dom_declared_flags: &mut u64,
) {
    // Walk the shared `UA_PROPERTY_TYPES` list (`ua_css.rs`), using `takes_root_ua_default`
    // for root defaults and updating `dom_declared_flags` for fast-path skip checks.
    for pt in crate::ua_css::UA_PROPERTY_TYPES {
        let is_root =
            crate::prop_cache::takes_root_ua_default(node_index, *pt, inherited_from_host);
        if let Some(ua_prop) = crate::ua_css::get_ua_default(node, is_root, *pt, ctx) {
            apply_css_property_to_compact(ua_prop, tier1, dims, cold, text, font_hash_map);
            update_dom_declared_flags(ua_prop, dom_declared_flags);
        }
    }
}

/// Resolves `bolder` / `lighter` in `text[node_idx].font_weight` against the parent's
/// already-computed numeric slot (pre-order arena), using `root_parent` when there is no
/// parent (`None` for a document root, or the host's slot for a hosted root).
fn resolve_relative_font_weight(
    text: &mut [CompactTextProps],
    node_idx: usize,
    parent_id: Option<NodeId>,
    root_parent: Option<u16>,
) {
    let own = decode_font_weight_slot(text[node_idx].font_weight);
    if !own.is_relative() {
        return;
    }
    let parent_slot = parent_id
        .map_or(root_parent, |pid| {
            Some(pid.index())
                .filter(|&pi| pi < node_idx)
                .map(|pi| text[pi].font_weight)
        })
        .unwrap_or(0);
    text[node_idx].font_weight =
        encode_font_weight_slot(own.computed(decode_font_weight_slot(parent_slot)));
}

fn resolve_font_size_to_px(
    tier2_dims: &mut [CompactNodeProps],
    node_idx: usize,
    parent_id: Option<NodeId>,
) {
    resolve_font_size_to_px_against(tier2_dims, node_idx, parent_id, 16.0);
}

/// Like [`resolve_font_size_to_px`], resolving root `em`/`%` against `root_parent_px`
/// (`16.0` for a document root, or the host's computed font size for a hosted root).
fn resolve_font_size_to_px_against(
    tier2_dims: &mut [CompactNodeProps],
    node_idx: usize,
    parent_id: Option<NodeId>,
    root_parent_px: f32,
) {
    let raw_fs = tier2_dims[node_idx].font_size;
    if raw_fs == U32_SENTINEL || raw_fs >= U32_SENTINEL_THRESHOLD {
        return;
    }
    let pv = match decode_pixel_value_u32(raw_fs) {
        Some(pv) if pv.metric != SizeMetric::Px => pv,
        _ => return,
    };

    // Pre-order arena invariant: only trust parent `font_size` when `pid < node_idx` and
    // in bounds, otherwise fall back to `root_parent_px` instead of reading an unresolved value.
    let parent_font_size_px = parent_id.map_or(root_parent_px, |pid| {
        let pi = pid.index();
        debug_assert!(
            pi < node_idx,
            "compact font-size resolve: non-pre-order arena — node {node_idx}'s parent {pi} \
             font-size is not yet resolved",
        );
        if pi < node_idx {
            tier2_dims
                .get(pi)
                .and_then(|p| decode_pixel_value_u32(p.font_size))
                .map_or(16.0, |ppv| ppv.number.get())
        } else {
            16.0
        }
    });

    let resolved_px = match pv.metric {
        SizeMetric::Em => pv.number.get() * parent_font_size_px,
        SizeMetric::Percent => pv.number.get() / 100.0 * parent_font_size_px,
        SizeMetric::Rem => {
            // `rem` on the root element resolves against the 16px initial value rather than
            // `tier2_dims[0]`, which still holds the root's unresolved `rem` factor.
            let rem_base = if parent_id.is_none() {
                16.0
            } else {
                tier2_dims
                    .first()
                    .and_then(|r| decode_pixel_value_u32(r.font_size))
                    .map_or(16.0, |rpv| rpv.number.get())
            };
            rem_base * pv.number.get()
        }
        // Convert all absolute units via `PixelValue::absolute_px` to match the slow cascade;
        // kept exhaustive (no catch-all arm) so new `SizeMetric` variants must be handled explicitly.
        SizeMetric::Px | SizeMetric::Pt | SizeMetric::In | SizeMetric::Cm | SizeMetric::Mm => {
            let Some(px) = pv.absolute_px() else {
                return;
            };
            px
        }
        // Viewport units cannot be resolved without viewport dimensions; kept as raw numbers
        // (`vw_font_size_sets_the_viewport_units_flag` in `tests/resize_relayout_bug.rs`).
        SizeMetric::Vw | SizeMetric::Vh | SizeMetric::Vmin | SizeMetric::Vmax => pv.number.get(),
    };
    tier2_dims[node_idx].font_size =
        encode_pixel_value_u32(&azul_css::props::basic::pixel::PixelValue::px(resolved_px));
}

/// Regression tests for [`resolve_font_size_to_px_against`] unit resolution.
#[cfg(test)]
mod audit_a8_tests {
    use azul_css::{
        compact_cache::{decode_pixel_value_u32, encode_pixel_value_u32, CompactNodeProps},
        props::basic::{
            length::SizeMetric,
            pixel::{parse_pixel_value, PixelValue},
        },
    };

    use super::resolve_font_size_to_px_against;
    use crate::dom::NodeId;

    /// The compact slot of a child of a 20 px parent that declares `declared`.
    fn resolved(declared: PixelValue) -> PixelValue {
        let mut dims = vec![CompactNodeProps::default(); 2];
        dims[0].font_size = encode_pixel_value_u32(&PixelValue::px(20.0));
        dims[1].font_size = encode_pixel_value_u32(&declared);
        resolve_font_size_to_px_against(&mut dims, 1, Some(NodeId::new(0)), 16.0);
        decode_pixel_value_u32(dims[1].font_size).expect("a length, not a sentinel")
    }

    /// Absolute font-size units (`in`, `pt`, `cm`, `mm`, `pc`, `Q`) convert to `px` in the
    /// compact slot identically to `PixelValue::absolute_px`.
    #[test]
    fn a_font_size_in_an_absolute_unit_is_its_px_in_the_compact_slot() {
        for (css, px) in [
            ("96px", 96.0_f32),
            ("1in", 96.0),
            ("72pt", 96.0),
            ("2.54cm", 96.0),
            ("25.4mm", 96.0),
            ("6pc", 96.0),
            ("101.6Q", 96.0),
            ("101.6q", 96.0),
            ("0.5in", 48.0),
            ("12pt", 16.0),
        ] {
            let declared = parse_pixel_value(css).unwrap_or_else(|e| {
                panic!("`{css}` is a length: {e:?}");
            });
            let slot = resolved(declared);
            assert_eq!(slot.metric, SizeMetric::Px, "`{css}` is resolved to px");
            assert_eq!(
                slot.number.get(),
                px,
                "`font-size: {css}` is {px} px in the compact slot"
            );
            // The cascade's conversion is the same function: the same number.
            assert_eq!(
                declared.absolute_px().map(|v| PixelValue::px(v).number.get()),
                Some(px),
                "`{css}` is {px} px for the cascade"
            );
        }
    }

    /// Relative and viewport font-size units resolve against the parent and return `None` from
    /// `absolute_px`.
    #[test]
    fn a_relative_font_size_has_no_absolute_px() {
        assert_eq!(resolved(PixelValue::em(2.0)).number.get(), 40.0);
        assert_eq!(resolved(PixelValue::percent(50.0)).number.get(), 10.0);
        for metric in [
            SizeMetric::Em,
            SizeMetric::Rem,
            SizeMetric::Percent,
            SizeMetric::Vw,
            SizeMetric::Vh,
            SizeMetric::Vmin,
            SizeMetric::Vmax,
        ] {
            assert_eq!(PixelValue::from_metric(metric, 3.0).absolute_px(), None, "{metric:?}");
        }
    }
}

/// The font size `rem` and an unknown font size fall back to: the CSS
/// initial `medium`, 16px.
const DEFAULT_LINE_HEIGHT_ROOT_PX: f32 = 16.0;

/// Encodes `line-height` into its compact slot ([`decode_line_height`]).
///
/// When `font_size_px` is `Some`, `em`/`%` values compute to an inheritable `px` length;
/// when `None`, they are stored as a factor. Numbers stay unitless, `rem` scales against
/// `root_font_size_px`, and viewport units encode as `I16_AUTO` (cascade fallback).
fn encode_line_height(
    lh: &azul_css::props::style::text::StyleLineHeight,
    font_size_px: Option<f32>,
    root_font_size_px: f32,
) -> i16 {
    use azul_css::props::style::text::StyleLineHeight;
    // A factor of the font size: the px it comes to when the size is known.
    let of_font_size = |factor: f32| {
        font_size_px.map_or_else(
            || encode_line_height_factor(factor),
            |fs| encode_line_height_px(factor * fs),
        )
    };
    match lh {
        StyleLineHeight::Normal => I16_SENTINEL,
        StyleLineHeight::Number(n) => encode_line_height_factor(n.get()),
        StyleLineHeight::Percentage(p) => of_font_size(p.normalized()),
        StyleLineHeight::Length(l) => match l.metric {
            SizeMetric::Vw | SizeMetric::Vh | SizeMetric::Vmin | SizeMetric::Vmax => I16_AUTO,
            SizeMetric::Em => of_font_size(l.number.get()),
            SizeMetric::Percent => of_font_size(l.number.get() / 100.0),
            // The absolute units and `rem` (no catch-all: a new unit is
            // named here before this compiles). `to_pixels_internal` has the
            // factors of `absolute_length_to_px`.
            SizeMetric::Px
            | SizeMetric::Pt
            | SizeMetric::In
            | SizeMetric::Cm
            | SizeMetric::Mm
            | SizeMetric::Rem => {
                encode_line_height_px(l.to_pixels_internal(0.0, 0.0, root_font_size_px))
            }
        },
    }
}

/// The resolved px font size in a node's compact `font_size` slot, the CSS
/// initial 16px when it holds none.
fn compact_font_size_px(dims: &CompactNodeProps) -> f32 {
    decode_pixel_value_u32(dims.font_size)
        .filter(|pv| pv.metric == SizeMetric::Px)
        .map_or(DEFAULT_LINE_HEIGHT_ROOT_PX, |pv| pv.number.get())
}

/// Track a node's own winning `line-height` declaration while the builder
/// applies its properties in cascade order: the last one with a value wins,
/// as in [`apply_css_property_to_compact`].
const fn note_line_height(
    prop: &CssProperty,
    own: &mut Option<azul_css::props::style::text::StyleLineHeight>,
) {
    if let CssProperty::LineHeight(v) = prop {
        if let Some(lh) = v.get_property() {
            *own = Some(*lh);
        }
    }
}

/// Returns `true` if `prop` uses viewport units (`vw`, `vh`, `vmin`, `vmax`) across
/// compact-encoded pixel properties (feeds `CompactLayoutCache::uses_viewport_units`).
///
/// `calc()` widths and heights are flagged conservatively without walking the AST.
fn css_property_uses_viewport_units(prop: &CssProperty) -> bool {
    use azul_css::props::basic::{length::SizeMetric, pixel::PixelValue};
    const fn pv(p: &PixelValue) -> bool {
        matches!(
            p.metric,
            SizeMetric::Vw | SizeMetric::Vh | SizeMetric::Vmin | SizeMetric::Vmax
        )
    }
    fn inner<T: HasInnerPixelValue>(v: &CssPropertyValue<T>) -> bool {
        matches!(v, CssPropertyValue::Exact(x) if pv(&x.get_inner_pixel()))
    }
    fn track(sizing: &GridTrackSizing) -> bool {
        match sizing {
            GridTrackSizing::Fixed(p) | GridTrackSizing::FitContent(p) => pv(p),
            GridTrackSizing::MinMax(both) => track(&both.min) || track(&both.max),
            GridTrackSizing::Fr(_)
            | GridTrackSizing::MinContent
            | GridTrackSizing::MaxContent
            | GridTrackSizing::Auto => false,
        }
    }
    use azul_css::props::layout::{
        dimensions::{LayoutHeight, LayoutWidth},
        flex::LayoutFlexBasis,
        grid::GridTrackSizing,
    };
    match prop {
        CssProperty::Width(v) => matches!(v, CssPropertyValue::Exact(w) if match w {
            LayoutWidth::Px(p) | LayoutWidth::FitContent(p) => pv(p),
            LayoutWidth::Calc(_) => true,
            _ => false,
        }),
        CssProperty::Height(v) => matches!(v, CssPropertyValue::Exact(h) if match h {
            LayoutHeight::Px(p) | LayoutHeight::FitContent(p) => pv(p),
            LayoutHeight::Calc(_) => true,
            _ => false,
        }),
        CssProperty::FlexBasis(v) => {
            matches!(v, CssPropertyValue::Exact(LayoutFlexBasis::Exact(p)) if pv(p))
        }
        CssProperty::Gap(v) => inner(v),
        CssProperty::RowGap(v) => inner(v),
        CssProperty::ColumnGap(v) => inner(v),
        CssProperty::GridTemplateColumns(CssPropertyValue::Exact(v))
        | CssProperty::GridTemplateRows(CssPropertyValue::Exact(v)) => v.tracks.iter().any(track),
        CssProperty::GridAutoColumns(CssPropertyValue::Exact(v))
        | CssProperty::GridAutoRows(CssPropertyValue::Exact(v)) => v.tracks.iter().any(track),
        CssProperty::MinWidth(v) => inner(v),
        CssProperty::MaxWidth(v) => inner(v),
        CssProperty::MinHeight(v) => inner(v),
        CssProperty::MaxHeight(v) => inner(v),
        CssProperty::FontSize(v) => inner(v),
        CssProperty::PaddingTop(v) => inner(v),
        CssProperty::PaddingRight(v) => inner(v),
        CssProperty::PaddingBottom(v) => inner(v),
        CssProperty::PaddingLeft(v) => inner(v),
        CssProperty::MarginTop(v) => inner(v),
        CssProperty::MarginRight(v) => inner(v),
        CssProperty::MarginBottom(v) => inner(v),
        CssProperty::MarginLeft(v) => inner(v),
        CssProperty::BorderTopWidth(v) => inner(v),
        CssProperty::BorderRightWidth(v) => inner(v),
        CssProperty::BorderBottomWidth(v) => inner(v),
        CssProperty::BorderLeftWidth(v) => inner(v),
        CssProperty::Top(v) => inner(v),
        CssProperty::Right(v) => inner(v),
        CssProperty::Bottom(v) => inner(v),
        CssProperty::Left(v) => inner(v),
        CssProperty::LetterSpacing(v) => inner(v),
        CssProperty::WordSpacing(v) => inner(v),
        CssProperty::TextIndent(v) => inner(v),
        CssProperty::TabSize(v) => inner(v),
        CssProperty::LineHeight(v) => matches!(
            v,
            CssPropertyValue::Exact(azul_css::props::style::text::StyleLineHeight::Length(p))
                if pv(p)
        ),
        _ => false,
    }
}

// Direct CssProperty -> compact field writer

/// Applies a single `CssProperty` directly to the compact node slots.
#[inline]
// Each `scrollbar-*` / `counter-*` variant wraps a distinct value type, so an or-pattern
// binding cannot share a single arm.
#[allow(clippy::match_same_arms)]
// fixed-point encoders: z-index / line-height are range-checked before the
// narrowing cast, and opacity is clamped to [0,1] then scaled to [0,254] (u8).
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
#[allow(clippy::too_many_lines, clippy::cognitive_complexity)] // large but cohesive: single-purpose
                                                               // parser/builder/dispatch (one
                                                               // branch per input variant)
fn apply_css_property_to_compact(
    prop: &CssProperty,
    tier1: &mut u64,
    dims: &mut CompactNodeProps,
    cold: &mut CompactNodePropsCold,
    text: &mut CompactTextProps,
    font_hash_map: &mut alloc::collections::BTreeMap<
        u64,
        azul_css::props::basic::font::StyleFontFamilyVec,
    >,
) {
    macro_rules! set_tier1 {
        ($v:expr, $shift:expr, $mask:expr, $encoder:ident) => {
            if let Some(exact) = $v.get_property() {
                let encoded = u64::from($encoder(*exact));
                let shifted_mask = $mask << $shift;
                *tier1 = (*tier1 & !shifted_mask) | ((encoded & $mask) << $shift);
            }
        };
    }

    match prop {
        // Tier 1 enums
        CssProperty::Display(v) => set_tier1!(v, DISPLAY_SHIFT, DISPLAY_MASK, layout_display_to_u8),
        CssProperty::Position(v) => {
            set_tier1!(v, POSITION_SHIFT, POSITION_MASK, layout_position_to_u8);
        }
        CssProperty::Float(v) => set_tier1!(v, FLOAT_SHIFT, FLOAT_MASK, layout_float_to_u8),
        CssProperty::OverflowX(v) => {
            set_tier1!(v, OVERFLOW_X_SHIFT, OVERFLOW_MASK, layout_overflow_to_u8);
        }
        CssProperty::OverflowY(v) => {
            set_tier1!(v, OVERFLOW_Y_SHIFT, OVERFLOW_MASK, layout_overflow_to_u8);
        }
        // +spec:overflow:17654b - Map logical `overflow-block`/`overflow-inline` to the physical
        // axis using the writing mode currently in `tier1` (last-wins in declaration order).
        CssProperty::OverflowBlock(v) => {
            if let Some(val) = v.get_property() {
                let wm_bits = ((*tier1 >> WRITING_MODE_SHIFT) & WRITING_MODE_MASK) as u8;
                let vertical = wm_bits
                    == layout_writing_mode_to_u8(
                        azul_css::props::layout::wrapping::LayoutWritingMode::VerticalRl,
                    )
                    || wm_bits
                        == layout_writing_mode_to_u8(
                            azul_css::props::layout::wrapping::LayoutWritingMode::VerticalLr,
                        );
                let shift = if vertical {
                    OVERFLOW_X_SHIFT
                } else {
                    OVERFLOW_Y_SHIFT
                };
                let enc = u64::from(layout_overflow_to_u8(*val));
                *tier1 = (*tier1 & !(OVERFLOW_MASK << shift)) | ((enc & OVERFLOW_MASK) << shift);
            }
        }
        CssProperty::OverflowInline(v) => {
            if let Some(val) = v.get_property() {
                let wm_bits = ((*tier1 >> WRITING_MODE_SHIFT) & WRITING_MODE_MASK) as u8;
                let vertical = wm_bits
                    == layout_writing_mode_to_u8(
                        azul_css::props::layout::wrapping::LayoutWritingMode::VerticalRl,
                    )
                    || wm_bits
                        == layout_writing_mode_to_u8(
                            azul_css::props::layout::wrapping::LayoutWritingMode::VerticalLr,
                        );
                let shift = if vertical {
                    OVERFLOW_Y_SHIFT
                } else {
                    OVERFLOW_X_SHIFT
                };
                let enc = u64::from(layout_overflow_to_u8(*val));
                *tier1 = (*tier1 & !(OVERFLOW_MASK << shift)) | ((enc & OVERFLOW_MASK) << shift);
            }
        }
        CssProperty::BoxSizing(v) => set_tier1!(
            v,
            BOX_SIZING_SHIFT,
            BOX_SIZING_MASK,
            layout_box_sizing_to_u8
        ),
        CssProperty::FlexDirection(v) => set_tier1!(
            v,
            FLEX_DIRECTION_SHIFT,
            FLEX_DIR_MASK,
            layout_flex_direction_to_u8
        ),
        CssProperty::FlexWrap(v) => {
            set_tier1!(v, FLEX_WRAP_SHIFT, FLEX_WRAP_MASK, layout_flex_wrap_to_u8);
        }
        CssProperty::JustifyContent(v) => set_tier1!(
            v,
            JUSTIFY_CONTENT_SHIFT,
            JUSTIFY_MASK,
            layout_justify_content_to_u8
        ),
        CssProperty::AlignItems(v) => {
            set_tier1!(v, ALIGN_ITEMS_SHIFT, ALIGN_MASK, layout_align_items_to_u8);
        }
        CssProperty::AlignContent(v) => set_tier1!(
            v,
            ALIGN_CONTENT_SHIFT,
            ALIGN_MASK,
            layout_align_content_to_u8
        ),
        CssProperty::WritingMode(v) => set_tier1!(
            v,
            WRITING_MODE_SHIFT,
            WRITING_MODE_MASK,
            layout_writing_mode_to_u8
        ),
        CssProperty::Clear(v) => set_tier1!(v, CLEAR_SHIFT, CLEAR_MASK, layout_clear_to_u8),
        CssProperty::FontStyle(v) => {
            set_tier1!(v, FONT_STYLE_SHIFT, FONT_STYLE_MASK, style_font_style_to_u8);
            // An oblique angle (and a reset to 0 by `normal` / `italic`) goes to the text tier.
            if let Some(exact) = v.get_property() {
                text.font_oblique = encode_font_oblique_slot(*exact);
            }
        }
        CssProperty::TextAlign(v) => {
            set_tier1!(v, TEXT_ALIGN_SHIFT, TEXT_ALIGN_MASK, style_text_align_to_u8);
        }
        CssProperty::Visibility(v) => {
            set_tier1!(v, VISIBILITY_SHIFT, VISIBILITY_MASK, style_visibility_to_u8);
        }
        CssProperty::WhiteSpace(v) => set_tier1!(
            v,
            WHITE_SPACE_SHIFT,
            WHITE_SPACE_MASK,
            style_white_space_to_u8
        ),
        CssProperty::Direction(v) => {
            set_tier1!(v, DIRECTION_SHIFT, DIRECTION_MASK, style_direction_to_u8);
        }
        CssProperty::VerticalAlign(v) => set_tier1!(
            v,
            VERTICAL_ALIGN_SHIFT,
            VERTICAL_ALIGN_MASK,
            style_vertical_align_to_u8
        ),
        // `cursor` is stored in `CompactNodePropsCold::cursor` because the tier-1 word is full
        // (those bits belong to `align-self`).
        CssProperty::Cursor(v) => {
            if let Some(exact) = v.get_property() {
                cold.cursor = cursor_to_u8(*exact);
            }
        }
        CssProperty::BorderCollapse(v) => set_tier1!(
            v,
            BORDER_COLLAPSE_SHIFT,
            BORDER_COLLAPSE_MASK,
            border_collapse_to_u8
        ),
        CssProperty::AlignSelf(v) => set_tier1!(
            v,
            ALIGN_SELF_SHIFT,
            ALIGN_SELF_MASK,
            layout_align_self_to_u8
        ),
        CssProperty::JustifySelf(v) => set_tier1!(
            v,
            JUSTIFY_SELF_SHIFT,
            JUSTIFY_SELF_MASK,
            layout_justify_self_to_u8
        ),
        CssProperty::GridAutoFlow(v) => set_tier1!(
            v,
            GRID_AUTO_FLOW_SHIFT,
            GRID_AUTO_FLOW_MASK,
            layout_grid_auto_flow_to_u8
        ),
        CssProperty::JustifyItems(v) => set_tier1!(
            v,
            JUSTIFY_ITEMS_SHIFT,
            JUSTIFY_ITEMS_MASK,
            layout_justify_items_to_u8
        ),

        // Tier 2 dimensions
        CssProperty::Width(v) => {
            dims.width = encode_layout_width(v);
        }
        CssProperty::Height(v) => {
            dims.height = encode_layout_height(v);
        }
        CssProperty::MinWidth(v) => {
            dims.min_width = encode_pixel_prop(v);
        }
        CssProperty::MaxWidth(v) => {
            dims.max_width = encode_pixel_prop(v);
        }
        CssProperty::MinHeight(v) => {
            dims.min_height = encode_pixel_prop(v);
        }
        CssProperty::MaxHeight(v) => {
            dims.max_height = encode_pixel_prop(v);
        }
        CssProperty::FlexBasis(v) => {
            dims.flex_basis = encode_flex_basis(v);
        }
        CssProperty::FontSize(v) => {
            dims.font_size = encode_pixel_prop(v);
        }
        CssProperty::PaddingTop(v) => {
            dims.padding_top = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::PaddingRight(v) => {
            dims.padding_right = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::PaddingBottom(v) => {
            dims.padding_bottom = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::PaddingLeft(v) => {
            dims.padding_left = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::MarginTop(v) => {
            dims.margin_top = encode_margin_px_slot(v);
        }
        CssProperty::MarginRight(v) => {
            dims.margin_right = encode_margin_px_slot(v);
        }
        CssProperty::MarginBottom(v) => {
            dims.margin_bottom = encode_margin_px_slot(v);
        }
        CssProperty::MarginLeft(v) => {
            dims.margin_left = encode_margin_px_slot(v);
        }
        CssProperty::BorderTopWidth(v) => {
            dims.border_top_width = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::BorderRightWidth(v) => {
            dims.border_right_width = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::BorderBottomWidth(v) => {
            dims.border_bottom_width = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::BorderLeftWidth(v) => {
            dims.border_left_width = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::Top(v) => {
            dims.top = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::Right(v) => {
            dims.right = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::Bottom(v) => {
            dims.bottom = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::Left(v) => {
            dims.left = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::FlexGrow(v) => {
            if let Some(exact) = v.get_property() {
                dims.flex_grow = encode_flex_u16(exact.inner.get());
            }
        }
        CssProperty::FlexShrink(v) => {
            if let Some(exact) = v.get_property() {
                dims.flex_shrink = encode_flex_u16(exact.inner.get());
            }
        }

        // A gap in px is kept as it is; one in em, rem or a percentage needs the node's font
        // sizes or its box: the sentinel sends the layout to the cascade for it (0 would read
        // as no gap at all).
        CssProperty::RowGap(v) => {
            if let Some(g) = v.get_property() {
                dims.row_gap = encode_gap_px_slot(g.inner);
            }
        }
        CssProperty::ColumnGap(v) => {
            if let Some(g) = v.get_property() {
                dims.column_gap = encode_gap_px_slot(g.inner);
            }
        }
        CssProperty::Gap(v) => {
            if let Some(g) = v.get_property() {
                let enc = encode_gap_px_slot(g.inner);
                dims.row_gap = enc;
                dims.column_gap = enc;
            }
        }

        // Grid placement (compact encoding for common Auto/Line cases)
        CssProperty::GridColumn(v) => {
            if let Some(gp) = v.get_property() {
                cold.grid_col_start = encode_grid_line(&gp.grid_start);
                cold.grid_col_end = encode_grid_line(&gp.grid_end);
            }
        }
        CssProperty::GridRow(v) => {
            if let Some(gp) = v.get_property() {
                cold.grid_row_start = encode_grid_line(&gp.grid_start);
                cold.grid_row_end = encode_grid_line(&gp.grid_end);
            }
        }

        // Tier 2 cold
        CssProperty::ZIndex(v) => {
            if let Some(exact) = v.get_property() {
                match exact {
                    LayoutZIndex::Auto => cold.z_index = I16_AUTO,
                    LayoutZIndex::Integer(z) => {
                        // Range-check both ends so large negative z-index values do not wrap positive.
                        cold.z_index = if *z >= -32768 && *z < i32::from(I16_SENTINEL_THRESHOLD) {
                            *z as i16
                        } else {
                            I16_SENTINEL
                        };
                    }
                }
            }
        }
        CssProperty::BorderTopStyle(v) => {
            if let Some(exact) = v.get_property() {
                let bs = u16::from(border_style_to_u8(exact.inner));
                cold.border_styles_packed = (cold.border_styles_packed & !0x000F) | bs;
            }
        }
        CssProperty::BorderRightStyle(v) => {
            if let Some(exact) = v.get_property() {
                let bs = u16::from(border_style_to_u8(exact.inner));
                cold.border_styles_packed = (cold.border_styles_packed & !0x00F0) | (bs << 4);
            }
        }
        CssProperty::BorderBottomStyle(v) => {
            if let Some(exact) = v.get_property() {
                let bs = u16::from(border_style_to_u8(exact.inner));
                cold.border_styles_packed = (cold.border_styles_packed & !0x0F00) | (bs << 8);
            }
        }
        CssProperty::BorderLeftStyle(v) => {
            if let Some(exact) = v.get_property() {
                let bs = u16::from(border_style_to_u8(exact.inner));
                cold.border_styles_packed = (cold.border_styles_packed & !0xF000) | (bs << 12);
            }
        }
        CssProperty::BorderTopColor(v) => {
            if let Some(c) = v.get_property() {
                cold.border_top_color = encode_color_u32(&c.inner);
            }
        }
        CssProperty::BorderRightColor(v) => {
            if let Some(c) = v.get_property() {
                cold.border_right_color = encode_color_u32(&c.inner);
            }
        }
        CssProperty::BorderBottomColor(v) => {
            if let Some(c) = v.get_property() {
                cold.border_bottom_color = encode_color_u32(&c.inner);
            }
        }
        CssProperty::BorderLeftColor(v) => {
            if let Some(c) = v.get_property() {
                cold.border_left_color = encode_color_u32(&c.inner);
            }
        }
        CssProperty::BorderSpacing(v) => {
            if let Some(spacing) = v.get_property() {
                cold.border_spacing_h = encode_border_spacing_i16(spacing.horizontal);
                cold.border_spacing_v = encode_border_spacing_i16(spacing.vertical);
            }
        }
        CssProperty::TabSize(v) => {
            cold.tab_size = encode_tab_size_i16(v);
        }

        // Tier 2b text
        // The weight (a `bolder` / `lighter` as its sentinel until the builder resolves it
        // against the parent's), the width and the slant of the font.
        CssProperty::FontWeight(v) => {
            if let Some(exact) = v.get_property() {
                text.font_weight = encode_font_weight_slot(*exact);
            }
        }
        CssProperty::FontStretch(v) => {
            if let Some(exact) = v.get_property() {
                text.font_stretch = encode_font_stretch_slot(*exact);
            }
        }
        CssProperty::TextColor(v) => {
            // CSS-wide keywords encode as 0 so readers fall back to the cascade instead of keeping
            // the inherited color.
            text.text_color = v.get_property().map_or(0, |color| {
                let c = &color.inner;
                (u32::from(c.r) << 24)
                    | (u32::from(c.g) << 16)
                    | (u32::from(c.b) << 8)
                    | u32::from(c.a)
            });
        }
        CssProperty::FontFamily(v) => {
            if let Some(families) = v.get_property() {
                let mut hasher = DefaultHasher::new();
                families.hash(&mut hasher);
                let h = hasher.finish();
                let h = if h == 0 { 1 } else { h };
                text.font_family_hash = h;
                font_hash_map.insert(h, families.clone());
            }
        }
        CssProperty::LineHeight(v) => {
            if let Some(lh) = v.get_property() {
                // Store `em`/`%` as a factor here; the inheritance builder re-encodes it once this
                // node's font size is resolved.
                text.line_height = encode_line_height(lh, None, DEFAULT_LINE_HEIGHT_ROOT_PX);
            }
        }
        CssProperty::LetterSpacing(v) => {
            text.letter_spacing = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::WordSpacing(v) => {
            text.word_spacing = encode_css_pixel_as_px_slot(v);
        }
        CssProperty::TextIndent(v) => {
            text.text_indent = encode_css_pixel_as_px_slot(v);
        }

        // Border radii (cold): px x 10 in an i16; a radius the slot cannot hold
        // (a percentage, an em, beyond its range) as "read the cascade"
        // (`encode_radius_i16`); the sentinel stays = unset/0
        CssProperty::BorderTopLeftRadius(v) => {
            if let Some(exact) = v.get_property() {
                cold.border_top_left_radius = encode_radius_i16(exact.inner);
            }
        }
        CssProperty::BorderTopRightRadius(v) => {
            if let Some(exact) = v.get_property() {
                cold.border_top_right_radius = encode_radius_i16(exact.inner);
            }
        }
        CssProperty::BorderBottomLeftRadius(v) => {
            if let Some(exact) = v.get_property() {
                cold.border_bottom_left_radius = encode_radius_i16(exact.inner);
            }
        }
        CssProperty::BorderBottomRightRadius(v) => {
            if let Some(exact) = v.get_property() {
                cold.border_bottom_right_radius = encode_radius_i16(exact.inner);
            }
        }

        // Opacity: encode as 0-254, 255 = sentinel (unset/default = 1.0)
        CssProperty::Opacity(v) => {
            if let Some(exact) = v.get_property() {
                let o = exact.inner.normalized().clamp(0.0, 1.0);
                let byte = (o * 254.0).round() as u8;
                // byte is in [0, 254], never collides with OPACITY_SENTINEL=255
                cold.opacity = byte;
            }
        }

        // has-flags: set bit whenever property is set (regardless of value).
        // Getter uses this as a fast "is the default" bail-out.
        CssProperty::Transform(v) => {
            if v.get_property().is_some() {
                cold.hot_flags |= HOT_FLAG_HAS_TRANSFORM;
            }
        }
        CssProperty::TransformOrigin(v) => {
            if v.get_property().is_some() {
                cold.hot_flags |= HOT_FLAG_HAS_TRANSFORM_ORIGIN;
            }
        }
        // All four shadow sides wrap the same StyleBoxShadowValue and set the
        // single has-box-shadow bit.
        CssProperty::BoxShadowTop(v)
        | CssProperty::BoxShadowBottom(v)
        | CssProperty::BoxShadowLeft(v)
        | CssProperty::BoxShadowRight(v) => {
            if v.get_property().is_some() {
                cold.hot_flags |= HOT_FLAG_HAS_BOX_SHADOW;
            }
        }
        CssProperty::TextDecoration(v) => {
            if v.get_property().is_some() {
                cold.hot_flags |= HOT_FLAG_HAS_TEXT_DECORATION;
            }
        }
        CssProperty::ScrollbarGutter(v) => {
            if let Some(exact) = v.get_property() {
                use azul_css::props::layout::overflow::StyleScrollbarGutter;
                let bits: u8 = match exact {
                    StyleScrollbarGutter::Auto => SCROLLBAR_GUTTER_AUTO,
                    StyleScrollbarGutter::Stable => SCROLLBAR_GUTTER_STABLE,
                    StyleScrollbarGutter::StableBothEdges => SCROLLBAR_GUTTER_BOTH_EDGES,
                };
                cold.hot_flags = (cold.hot_flags & !HOT_FLAG_SCROLLBAR_GUTTER_MASK)
                    | ((bits << HOT_FLAG_SCROLLBAR_GUTTER_SHIFT) & HOT_FLAG_SCROLLBAR_GUTTER_MASK);
            }
        }
        CssProperty::BackgroundContent(v) => {
            if v.get_property().is_some() {
                cold.hot_flags |= HOT_FLAG_HAS_BACKGROUND;
            }
        }
        CssProperty::BackgroundColor(v) => {
            if v.get_property().is_some() {
                cold.hot_flags |= HOT_FLAG_HAS_BACKGROUND;
            }
        }
        CssProperty::ClipPath(v) => {
            if v.get_property().is_some() {
                cold.hot_flags |= HOT_FLAG_HAS_CLIP_PATH;
            }
        }

        // Any scrollbar customization sets `EXTRA_FLAG_HAS_SCROLLBAR_CSS` so `get_scrollbar_style`
        // can return UA defaults directly when unset.
        CssProperty::ScrollbarTrack(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarThumb(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarButton(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarCorner(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarWidth(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarColor(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarVisibility(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarFadeDelay(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }
        CssProperty::ScrollbarFadeDuration(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_SCROLLBAR_CSS;
            }
        }

        // Rare paint/layout props with dedicated fast-path bits.
        CssProperty::CounterReset(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_COUNTER;
            }
        }
        CssProperty::CounterIncrement(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_COUNTER;
            }
        }
        CssProperty::CounterSet(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_COUNTER;
            }
        }
        // Both break-before/after wrap PageBreakValue and set the has-break bit.
        CssProperty::BreakBefore(v) | CssProperty::BreakAfter(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_BREAK;
            }
        }
        CssProperty::TextOrientation(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_TEXT_ORIENTATION;
            }
        }
        CssProperty::TextShadow(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_TEXT_SHADOW;
            }
        }
        CssProperty::BackdropFilter(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_BACKDROP_FILTER;
            }
        }
        CssProperty::Filter(v) => {
            if v.get_property().is_some() {
                cold.extra_flags |= EXTRA_FLAG_HAS_FILTER;
            }
        }
        CssProperty::MixBlendMode(v)
            if v.get_property().is_some() => {
                cold.extra_flags |= EXTRA_FLAG_HAS_MIX_BLEND_MODE;
            }

        // Non-compact properties (background, etc.) — handled by get_property_slow fallback
        _ => {}
    }
}

/// Resolves CSS-wide keywords on `prop` via [`CssPropertyCache::css_wide_value_of`]; returns
/// `None` after resetting the property's compact slots when the resolved value is `initial`.
#[allow(clippy::too_many_arguments)] // the declaration, its node and the node's slots
fn compact_value<'a>(
    cache: &'a CssPropertyCache,
    index: usize,
    prop: &'a CssProperty,
    tier1: &mut u64,
    dims: &mut CompactNodeProps,
    cold: &mut CompactNodePropsCold,
    text: &mut CompactTextProps,
    own_line_height: &mut Option<azul_css::props::style::text::StyleLineHeight>,
) -> Option<&'a CssProperty> {
    if prop.css_wide_keyword().is_none() {
        return Some(prop);
    }
    if let Some(value) = cache.css_wide_value_of(index, prop) {
        return Some(value);
    }
    let ty = prop.get_type();
    reset_compact_property(ty, tier1, dims, cold, text);
    if ty == azul_css::props::property::CssPropertyType::LineHeight {
        *own_line_height = None;
    }
    None
}

/// Resets the compact slots for `ty` to their CSS initial values while preserving presence
/// flags (which fall back to the slow cascade).
#[allow(clippy::too_many_lines)] // one arm per property the compact slots hold
#[allow(clippy::cast_possible_truncation)] // the writing-mode slot is three bits
fn reset_compact_property(
    ty: azul_css::props::property::CssPropertyType,
    tier1: &mut u64,
    dims: &mut CompactNodeProps,
    cold: &mut CompactNodePropsCold,
    text: &mut CompactTextProps,
) {
    use azul_css::props::property::CssPropertyType as T;

    let initial_dims = CompactNodeProps::default();
    let initial_cold = CompactNodePropsCold::default();
    let initial_text = CompactTextProps::default();
    // The physical overflow slot a logical one writes, as `apply_css_property_to_compact`
    // maps it through the writing mode.
    let vertical = {
        let wm = ((*tier1 >> WRITING_MODE_SHIFT) & WRITING_MODE_MASK) as u8;
        wm == layout_writing_mode_to_u8(
            azul_css::props::layout::wrapping::LayoutWritingMode::VerticalRl,
        ) || wm
            == layout_writing_mode_to_u8(
                azul_css::props::layout::wrapping::LayoutWritingMode::VerticalLr,
            )
    };
    let mut clear = |shift: u32, mask: u64| *tier1 &= !(mask << shift);
    let ty = match (ty, vertical) {
        (T::OverflowBlock, true) | (T::OverflowInline, false) => T::OverflowX,
        (T::OverflowBlock, false) | (T::OverflowInline, true) => T::OverflowY,
        (other, _) => other,
    };
    match ty {
        T::Display => clear(DISPLAY_SHIFT, DISPLAY_MASK),
        T::Position => clear(POSITION_SHIFT, POSITION_MASK),
        T::Float => clear(FLOAT_SHIFT, FLOAT_MASK),
        T::OverflowX => clear(OVERFLOW_X_SHIFT, OVERFLOW_MASK),
        T::OverflowY => clear(OVERFLOW_Y_SHIFT, OVERFLOW_MASK),
        T::BoxSizing => clear(BOX_SIZING_SHIFT, BOX_SIZING_MASK),
        T::FlexDirection => clear(FLEX_DIRECTION_SHIFT, FLEX_DIR_MASK),
        T::FlexWrap => clear(FLEX_WRAP_SHIFT, FLEX_WRAP_MASK),
        T::JustifyContent => clear(JUSTIFY_CONTENT_SHIFT, JUSTIFY_MASK),
        T::AlignItems => clear(ALIGN_ITEMS_SHIFT, ALIGN_MASK),
        T::AlignContent => clear(ALIGN_CONTENT_SHIFT, ALIGN_MASK),
        T::WritingMode => clear(WRITING_MODE_SHIFT, WRITING_MODE_MASK),
        T::Clear => clear(CLEAR_SHIFT, CLEAR_MASK),
        T::FontStyle => {
            clear(FONT_STYLE_SHIFT, FONT_STYLE_MASK);
            text.font_oblique = initial_text.font_oblique;
        }
        T::TextAlign => clear(TEXT_ALIGN_SHIFT, TEXT_ALIGN_MASK),
        T::Visibility => clear(VISIBILITY_SHIFT, VISIBILITY_MASK),
        T::WhiteSpace => clear(WHITE_SPACE_SHIFT, WHITE_SPACE_MASK),
        T::Direction => clear(DIRECTION_SHIFT, DIRECTION_MASK),
        T::VerticalAlign => clear(VERTICAL_ALIGN_SHIFT, VERTICAL_ALIGN_MASK),
        T::BorderCollapse => clear(BORDER_COLLAPSE_SHIFT, BORDER_COLLAPSE_MASK),
        T::AlignSelf => clear(ALIGN_SELF_SHIFT, ALIGN_SELF_MASK),
        T::JustifySelf => clear(JUSTIFY_SELF_SHIFT, JUSTIFY_SELF_MASK),
        T::GridAutoFlow => clear(GRID_AUTO_FLOW_SHIFT, GRID_AUTO_FLOW_MASK),
        T::JustifyItems => clear(JUSTIFY_ITEMS_SHIFT, JUSTIFY_ITEMS_MASK),
        T::Cursor => cold.cursor = initial_cold.cursor,

        T::Width => dims.width = initial_dims.width,
        T::Height => dims.height = initial_dims.height,
        T::MinWidth => dims.min_width = initial_dims.min_width,
        T::MaxWidth => dims.max_width = initial_dims.max_width,
        T::MinHeight => dims.min_height = initial_dims.min_height,
        T::MaxHeight => dims.max_height = initial_dims.max_height,
        T::FlexBasis => dims.flex_basis = initial_dims.flex_basis,
        T::FontSize => dims.font_size = initial_dims.font_size,
        T::PaddingTop => dims.padding_top = initial_dims.padding_top,
        T::PaddingRight => dims.padding_right = initial_dims.padding_right,
        T::PaddingBottom => dims.padding_bottom = initial_dims.padding_bottom,
        T::PaddingLeft => dims.padding_left = initial_dims.padding_left,
        T::MarginTop => dims.margin_top = initial_dims.margin_top,
        T::MarginRight => dims.margin_right = initial_dims.margin_right,
        T::MarginBottom => dims.margin_bottom = initial_dims.margin_bottom,
        T::MarginLeft => dims.margin_left = initial_dims.margin_left,
        T::BorderTopWidth => dims.border_top_width = initial_dims.border_top_width,
        T::BorderRightWidth => dims.border_right_width = initial_dims.border_right_width,
        T::BorderBottomWidth => dims.border_bottom_width = initial_dims.border_bottom_width,
        T::BorderLeftWidth => dims.border_left_width = initial_dims.border_left_width,
        T::Top => dims.top = initial_dims.top,
        T::Right => dims.right = initial_dims.right,
        T::Bottom => dims.bottom = initial_dims.bottom,
        T::Left => dims.left = initial_dims.left,
        T::FlexGrow => dims.flex_grow = initial_dims.flex_grow,
        T::FlexShrink => dims.flex_shrink = initial_dims.flex_shrink,
        T::RowGap => dims.row_gap = initial_dims.row_gap,
        T::ColumnGap => dims.column_gap = initial_dims.column_gap,
        T::Gap => {
            dims.row_gap = initial_dims.row_gap;
            dims.column_gap = initial_dims.column_gap;
        }

        T::GridColumn => {
            cold.grid_col_start = initial_cold.grid_col_start;
            cold.grid_col_end = initial_cold.grid_col_end;
        }
        T::GridRow => {
            cold.grid_row_start = initial_cold.grid_row_start;
            cold.grid_row_end = initial_cold.grid_row_end;
        }
        T::ZIndex => cold.z_index = initial_cold.z_index,
        T::BorderTopStyle => cold.border_styles_packed &= !0x000F,
        T::BorderRightStyle => cold.border_styles_packed &= !0x00F0,
        T::BorderBottomStyle => cold.border_styles_packed &= !0x0F00,
        T::BorderLeftStyle => cold.border_styles_packed &= !0xF000,
        T::BorderTopColor => cold.border_top_color = initial_cold.border_top_color,
        T::BorderRightColor => cold.border_right_color = initial_cold.border_right_color,
        T::BorderBottomColor => cold.border_bottom_color = initial_cold.border_bottom_color,
        T::BorderLeftColor => cold.border_left_color = initial_cold.border_left_color,
        T::BorderSpacing => {
            cold.border_spacing_h = initial_cold.border_spacing_h;
            cold.border_spacing_v = initial_cold.border_spacing_v;
        }
        T::TabSize => cold.tab_size = initial_cold.tab_size,
        T::BorderTopLeftRadius => {
            cold.border_top_left_radius = initial_cold.border_top_left_radius;
        }
        T::BorderTopRightRadius => {
            cold.border_top_right_radius = initial_cold.border_top_right_radius;
        }
        T::BorderBottomLeftRadius => {
            cold.border_bottom_left_radius = initial_cold.border_bottom_left_radius;
        }
        T::BorderBottomRightRadius => {
            cold.border_bottom_right_radius = initial_cold.border_bottom_right_radius;
        }
        T::Opacity => cold.opacity = initial_cold.opacity,
        T::ScrollbarGutter => cold.hot_flags &= !HOT_FLAG_SCROLLBAR_GUTTER_MASK,

        T::TextColor => text.text_color = initial_text.text_color,
        T::FontWeight => text.font_weight = initial_text.font_weight,
        T::FontStretch => text.font_stretch = initial_text.font_stretch,
        T::FontFamily => text.font_family_hash = initial_text.font_family_hash,
        T::LineHeight => text.line_height = initial_text.line_height,
        T::LetterSpacing => text.letter_spacing = initial_text.letter_spacing,
        T::WordSpacing => text.word_spacing = initial_text.word_spacing,
        T::TextIndent => text.text_indent = initial_text.text_indent,

        // Not in the slots, or a presence bit only: the cascade answers it.
        _ => {}
    }
}

/// Sets the DOM-level declared bit for rarely used text properties so callers such as
/// `translate_to_text3_constraints` can skip cascade walks when clear.
#[allow(clippy::too_many_lines)] // large but cohesive: one arm per declared-flag property
fn update_dom_declared_flags(prop: &CssProperty, flags: &mut u64) {
    // Only mark if the property value is actually "set" (not Auto/Initial/etc.).
    // Using `get_property().is_some()` mirrors the pattern used elsewhere in
    // this builder for has-X bits.
    match prop {
        CssProperty::ShapeInside(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_SHAPE_INSIDE;
            }
        }
        CssProperty::ShapeOutside(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_SHAPE_OUTSIDE;
            }
        }
        CssProperty::TextJustify(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_TEXT_JUSTIFY;
            }
        }
        CssProperty::TextIndent(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_TEXT_INDENT;
            }
        }
        CssProperty::ColumnCount(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_COLUMN_COUNT;
            }
        }
        CssProperty::ColumnGap(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_COLUMN_GAP;
            }
        }
        CssProperty::ColumnWidth(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_COLUMN_WIDTH;
            }
        }
        CssProperty::InitialLetter(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_INITIAL_LETTER;
            }
        }
        CssProperty::InitialLetterAlign(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_INITIAL_LETTER_ALIGN;
            }
        }
        CssProperty::LineClamp(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_LINE_CLAMP;
            }
        }
        CssProperty::HangingPunctuation(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_HANGING_PUNCTUATION;
            }
        }
        CssProperty::TextCombineUpright(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_TEXT_COMBINE_UPRIGHT;
            }
        }
        CssProperty::ExclusionMargin(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_EXCLUSION_MARGIN;
            }
        }
        CssProperty::ShapeMargin(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_SHAPE_MARGIN;
            }
        }
        CssProperty::FontVariantNumeric(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_FONT_VARIANT_NUMERIC;
            }
        }
        CssProperty::FontVariantCaps(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_FONT_VARIANT_CAPS;
            }
        }
        CssProperty::FontFeatureSettings(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_FONT_FEATURE_SETTINGS;
            }
        }
        // The rarely used font properties below flag a DOM only for a value other than
        // their initial one: the `font` shorthand resets them all, and a document that
        // only resets must keep the fast paths.
        CssProperty::FontVariationSettings(v) => {
            if v.get_property().is_some_and(|settings| !settings.is_normal()) {
                *flags |= DOM_HAS_FONT_VARIATION_SETTINGS;
            }
        }
        CssProperty::FontOpticalSizing(v) => {
            if v.get_property()
                .is_some_and(|sizing| *sizing != StyleFontOpticalSizing::Auto)
            {
                *flags |= DOM_HAS_FONT_OPTICAL_SIZING;
            }
        }
        CssProperty::FontKerning(v) => {
            if v.get_property()
                .is_some_and(|kerning| *kerning != StyleFontKerning::Auto)
            {
                *flags |= DOM_HAS_FONT_KERNING;
            }
        }
        CssProperty::TextWrap(v) => {
            if v.get_property().is_some_and(|wrap| *wrap != StyleTextWrap::Wrap) {
                *flags |= DOM_HAS_TEXT_WRAP;
            }
        }
        CssProperty::TextDecorationColor(v) => {
            if v.get_property()
                .is_some_and(|color| *color != StyleTextDecorationColor::CurrentColor)
            {
                *flags |= DOM_HAS_TEXT_DECORATION_COLOR;
            }
        }
        CssProperty::TextDecorationThickness(v) => {
            if v.get_property()
                .is_some_and(|thickness| *thickness != StyleTextDecorationThickness::Auto)
            {
                *flags |= DOM_HAS_TEXT_DECORATION_THICKNESS;
            }
        }
        CssProperty::TextDecorationStyle(v) => {
            if v.get_property()
                .is_some_and(|style| *style != StyleTextDecorationStyle::Solid)
            {
                *flags |= DOM_HAS_TEXT_DECORATION_STYLE;
            }
        }
        // `inherit` takes the parent's value: that one is declared somewhere, and sets the bit
        // itself unless it is `none`, so only a declaration that can paint is flagged.
        CssProperty::OutlineStyle(v) => {
            let paints = match v {
                CssPropertyValue::Exact(style) => style.inner != BorderStyle::None,
                CssPropertyValue::Inherit => true,
                _ => false,
            };
            if paints {
                *flags |= DOM_HAS_OUTLINE;
            }
        }
        CssProperty::TextUnderlineOffset(v) => {
            if v.get_property()
                .is_some_and(|offset| *offset != StyleTextUnderlineOffset::Auto)
            {
                *flags |= DOM_HAS_TEXT_UNDERLINE_OFFSET;
            }
        }
        CssProperty::TextUnderlinePosition(v) => {
            if v.get_property()
                .is_some_and(|position| *position != StyleTextUnderlinePosition::Auto)
            {
                *flags |= DOM_HAS_TEXT_UNDERLINE_POSITION;
            }
        }
        CssProperty::FontVariantPosition(v) => {
            if v.get_property()
                .is_some_and(|position| *position != StyleFontVariantPosition::Normal)
            {
                *flags |= DOM_HAS_FONT_VARIANT_POSITION;
            }
        }
        CssProperty::TextRendering(v) => {
            if v.get_property()
                .is_some_and(|rendering| *rendering != StyleTextRendering::Auto)
            {
                *flags |= DOM_HAS_TEXT_RENDERING;
            }
        }
        CssProperty::FontVariantLigatures(v) => {
            if v.get_property().is_some_and(|ligatures| !ligatures.is_normal()) {
                *flags |= DOM_HAS_FONT_VARIANT_LIGATURES;
            }
        }
        CssProperty::FontVariantEastAsian(v) => {
            if v.get_property().is_some_and(|east_asian| !east_asian.is_normal()) {
                *flags |= DOM_HAS_FONT_VARIANT_EAST_ASIAN;
            }
        }
        CssProperty::FontSynthesisWeight(v)
        | CssProperty::FontSynthesisStyle(v)
        | CssProperty::FontSynthesisSmallCaps(v)
        | CssProperty::FontSynthesisPosition(v) => {
            if v.get_property()
                .is_some_and(|synthesis| *synthesis != StyleFontSynthesis::Auto)
            {
                *flags |= DOM_HAS_FONT_SYNTHESIS;
            }
        }
        CssProperty::FlowInto(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_FLOW_INTO;
            }
        }
        CssProperty::FlowFrom(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_FLOW_FROM;
            }
        }
        CssProperty::TextTransform(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_TEXT_TRANSFORM;
            }
        }
        CssProperty::VerticalAlign(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_VERTICAL_ALIGN;
            }
        }
        CssProperty::Zoom(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_ZOOM_OR_ASPECT_RATIO;
            }
        }
        CssProperty::AspectRatio(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_ZOOM_OR_ASPECT_RATIO;
            }
        }
        CssProperty::TextOverflow(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_TEXT_OVERFLOW;
            }
        }
        CssProperty::HyphenationLanguage(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_HYPHENATION_LANGUAGE;
            }
        }
        CssProperty::UnicodeBidi(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_UNICODE_BIDI;
            }
        }
        CssProperty::TextBoxTrim(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_TEXT_BOX_TRIM;
            }
        }
        CssProperty::Hyphens(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_HYPHENS;
            }
        }
        CssProperty::WordBreak(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_WORD_BREAK;
            }
        }
        CssProperty::OverflowWrap(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_OVERFLOW_WRAP;
            }
        }
        CssProperty::LineBreak(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_LINE_BREAK;
            }
        }
        CssProperty::TextAlignLast(v) => {
            if v.get_property().is_some() {
                *flags |= DOM_HAS_TEXT_ALIGN_LAST;
            }
        }
        CssProperty::LineHeight(v)
            if v.get_property().is_some() => {
                *flags |= DOM_HAS_LINE_HEIGHT;
            }
        _ => {}
    }
}

// Dimension property encoder helpers

/// Encode a `GridLine` into i16: `Auto=I16_AUTO`, Line(n)=n, Span(n)=-(n).
/// Named lines fall back to `I16_SENTINEL` (not compact-encodable).
// const fn: the `n as i16` casts are guarded by explicit +/-32000 range checks.
#[allow(clippy::cast_possible_truncation)]
const fn encode_grid_line(line: &azul_css::props::layout::grid::GridLine) -> i16 {
    use azul_css::props::layout::grid::GridLine;
    match line {
        GridLine::Auto => I16_AUTO,
        GridLine::Line(n) => {
            if *n >= -32000 && *n <= 32000 {
                *n as i16
            } else {
                I16_SENTINEL
            }
        }
        GridLine::Span(n) => {
            if *n >= 1 && *n <= 32000 {
                -(*n as i16)
            } else {
                I16_SENTINEL
            }
        }
        GridLine::Named(_) => I16_SENTINEL,
    }
}

/// Encode a `CssPropertyValue`<LayoutWidth> into u32 compact form.
fn encode_layout_width<T: LayoutWidthLike>(val: &CssPropertyValue<T>) -> u32 {
    match val {
        CssPropertyValue::Exact(w) => w.encode_compact_u32(),
        CssPropertyValue::Auto => U32_AUTO,
        CssPropertyValue::Initial => U32_INITIAL,
        CssPropertyValue::Inherit => U32_INHERIT,
        CssPropertyValue::None => U32_NONE,
        _ => U32_SENTINEL,
    }
}

/// Encode a `CssPropertyValue`<LayoutHeight> into u32 compact form.
fn encode_layout_height<T: LayoutWidthLike>(val: &CssPropertyValue<T>) -> u32 {
    encode_layout_width(val)
}

/// Trait for types that can be encoded as compact u32 dimension values.
/// Implemented for `LayoutWidth`, `LayoutHeight` (which are Auto|Px|MinContent|MaxContent|Calc
/// enums).
trait LayoutWidthLike {
    fn encode_compact_u32(&self) -> u32;
}

impl LayoutWidthLike for LayoutWidth {
    fn encode_compact_u32(&self) -> u32 {
        match self {
            Self::Auto => U32_AUTO,
            Self::Px(pv) => encode_pixel_value_u32(pv),
            Self::MinContent => U32_MIN_CONTENT,
            Self::MaxContent => U32_MAX_CONTENT,
            // FitContent/Calc are not compact-encodable → overflow to tier 3.
            Self::FitContent(_) | Self::Calc(_) => U32_SENTINEL,
        }
    }
}

impl LayoutWidthLike for LayoutHeight {
    fn encode_compact_u32(&self) -> u32 {
        match self {
            Self::Auto => U32_AUTO,
            Self::Px(pv) => encode_pixel_value_u32(pv),
            Self::MinContent => U32_MIN_CONTENT,
            Self::MaxContent => U32_MAX_CONTENT,
            // FitContent/Calc are not compact-encodable → overflow to tier 3.
            Self::FitContent(_) | Self::Calc(_) => U32_SENTINEL,
        }
    }
}

/// Encode a `CssPropertyValue` wrapping a simple `PixelValue` struct (`LayoutMinWidth`, etc.)
fn encode_pixel_prop<T: HasInnerPixelValue>(val: &CssPropertyValue<T>) -> u32 {
    match val {
        CssPropertyValue::Exact(inner) => encode_pixel_value_u32(&inner.get_inner_pixel()),
        CssPropertyValue::Auto => U32_AUTO,
        CssPropertyValue::Initial => U32_INITIAL,
        CssPropertyValue::Inherit => U32_INHERIT,
        CssPropertyValue::None => U32_NONE,
        _ => U32_SENTINEL,
    }
}

/// Trait for dimension structs wrapping `inner: PixelValue`.
trait HasInnerPixelValue {
    fn get_inner_pixel(&self) -> azul_css::props::basic::pixel::PixelValue;
}

macro_rules! impl_has_inner_pixel {
    ($($ty:ty),*) => {
        $(
            impl HasInnerPixelValue for $ty {
                fn get_inner_pixel(&self) -> azul_css::props::basic::pixel::PixelValue {
                    self.inner
                }
            }
        )*
    };
}

impl_has_inner_pixel!(
    azul_css::props::layout::dimensions::LayoutMinWidth,
    azul_css::props::layout::dimensions::LayoutMaxWidth,
    azul_css::props::layout::dimensions::LayoutMinHeight,
    azul_css::props::layout::dimensions::LayoutMaxHeight,
    azul_css::props::basic::font::StyleFontSize,
    azul_css::props::layout::spacing::LayoutPaddingTop,
    azul_css::props::layout::spacing::LayoutPaddingRight,
    azul_css::props::layout::spacing::LayoutPaddingBottom,
    azul_css::props::layout::spacing::LayoutPaddingLeft,
    azul_css::props::layout::spacing::LayoutMarginTop,
    azul_css::props::layout::spacing::LayoutMarginRight,
    azul_css::props::layout::spacing::LayoutMarginBottom,
    azul_css::props::layout::spacing::LayoutMarginLeft,
    azul_css::props::style::border::LayoutBorderTopWidth,
    azul_css::props::style::border::LayoutBorderRightWidth,
    azul_css::props::style::border::LayoutBorderBottomWidth,
    azul_css::props::style::border::LayoutBorderLeftWidth,
    azul_css::props::layout::position::LayoutTop,
    azul_css::props::layout::position::LayoutRight,
    azul_css::props::layout::position::LayoutInsetBottom,
    azul_css::props::layout::position::LayoutLeft,
    azul_css::props::layout::grid::LayoutGap,
    azul_css::props::layout::spacing::LayoutColumnGap,
    azul_css::props::layout::spacing::LayoutRowGap,
    azul_css::props::style::text::StyleLetterSpacing,
    azul_css::props::style::text::StyleWordSpacing,
    azul_css::props::style::text::StyleTextIndent,
    azul_css::props::style::text::StyleTabSize
);

/// Encodes a `CssPropertyValue<T>` wrapping a `PixelValue` as tenths of a pixel (`i16`),
/// delegating to `azul_css::compact_cache::encode_css_pixel_as_i16`.
fn encode_css_pixel_as_i16<T: HasInnerPixelValue>(val: &CssPropertyValue<T>) -> i16 {
    let mapped = match val {
        CssPropertyValue::Exact(inner) => CssPropertyValue::Exact(inner.get_inner_pixel()),
        CssPropertyValue::Auto => CssPropertyValue::Auto,
        CssPropertyValue::Initial => CssPropertyValue::Initial,
        CssPropertyValue::Inherit => CssPropertyValue::Inherit,
        CssPropertyValue::None => CssPropertyValue::None,
        _ => return I16_SENTINEL,
    };
    azul_css::compact_cache::encode_css_pixel_as_i16(&mapped)
}

/// Encodes one `border-spacing` axis in tenths of a `px`, returning `I16_SENTINEL` for
/// non-`px` units or out-of-range lengths so readers fall back to the cascade.
fn encode_border_spacing_i16(spacing: azul_css::props::basic::pixel::PixelValue) -> i16 {
    if spacing.metric == SizeMetric::Px {
        encode_resolved_px_i16(spacing.number.get())
    } else {
        I16_SENTINEL
    }
}

/// Encodes `tab-size` space counts (`em` unit from number parsing) in tenths of a unit, or
/// `I16_AUTO` for explicit lengths (e.g. `30px`) so readers fall back to the cascade.
fn encode_tab_size_i16<T: HasInnerPixelValue>(val: &CssPropertyValue<T>) -> i16 {
    match val {
        CssPropertyValue::Exact(inner) => {
            let declared = inner.get_inner_pixel();
            if declared.metric == SizeMetric::Em {
                encode_resolved_px_i16(declared.number.get())
            } else {
                I16_AUTO
            }
        }
        _ => encode_css_pixel_as_i16(val),
    }
}

/// A box length (padding, border width, inset) for its slot: thousandths of a pixel
/// (`PxSlot`), the keywords as their sentinels. Delegates to the canonical
/// `azul_css::compact_cache::encode_css_pixel_as_px_slot`.
fn encode_css_pixel_as_px_slot<T: HasInnerPixelValue>(val: &CssPropertyValue<T>) -> PxSlot {
    let mapped = match val {
        CssPropertyValue::Exact(inner) => CssPropertyValue::Exact(inner.get_inner_pixel()),
        CssPropertyValue::Auto => CssPropertyValue::Auto,
        CssPropertyValue::Initial => CssPropertyValue::Initial,
        CssPropertyValue::Inherit => CssPropertyValue::Inherit,
        CssPropertyValue::None => CssPropertyValue::None,
        _ => return PX_SLOT_SENTINEL,
    };
    azul_css::compact_cache::encode_css_pixel_as_px_slot(&mapped)
}

/// A gap for the compact cache: px as it is, any other unit the sentinel (resolved from the
/// cascade, with the node's font sizes).
fn encode_gap_px_slot(gap: azul_css::props::basic::pixel::PixelValue) -> PxSlot {
    encode_px_slot(gap)
}

/// Encode margin: same as `encode_css_pixel_as_px_slot` but Auto is a distinct value.
fn encode_margin_px_slot<T: HasInnerPixelValue>(val: &CssPropertyValue<T>) -> PxSlot {
    encode_css_pixel_as_px_slot(val)
}

/// Encodes `CssPropertyValue<LayoutFlexBasis>` (`Auto | Exact(PixelValue)`) into its `u32` slot.
fn encode_flex_basis(val: &CssPropertyValue<LayoutFlexBasis>) -> u32 {
    match val {
        CssPropertyValue::Exact(fb) => match fb {
            LayoutFlexBasis::Auto => U32_AUTO,
            LayoutFlexBasis::Exact(pv) => encode_pixel_value_u32(pv),
        },
        CssPropertyValue::Auto => U32_AUTO,
        CssPropertyValue::Initial => U32_INITIAL,
        CssPropertyValue::Inherit => U32_INHERIT,
        CssPropertyValue::None => U32_NONE,
        _ => U32_SENTINEL,
    }
}

#[cfg(test)]
#[path = "compact_test.rs"]
mod compact_test;
