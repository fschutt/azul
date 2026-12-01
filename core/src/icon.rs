//! Generic callback-based icon provider and resolution pipeline.
//!
//! [`IconProviderHandle`] stores pack-qualified and named icon payloads as `RefAny`, plus pack
//! ranks, pack conditions, and user remap rules. Before cascade, [`resolve_icons_in_dom`]
//! replaces `NodeType::Icon` nodes via [`SharedIconProvider`]'s resolution cache.

use alloc::{
    boxed::Box,
    collections::BTreeMap,
    string::{String, ToString},
    sync::Arc,
    vec::Vec,
};
use core::{fmt, mem::ManuallyDrop};
#[cfg(feature = "std")]
use std::sync::Mutex;

#[cfg(not(feature = "std"))]
use self::nostd_lock::Mutex;

/// Minimal `no_std` spinlock that mirrors the slice of the `std::sync::Mutex`
/// API actually used by this module (`new` + `lock` returning a `Result`).
#[cfg(not(feature = "std"))]
mod nostd_lock {
    use core::{
        cell::UnsafeCell,
        ops::{Deref, DerefMut},
        sync::atomic::{AtomicBool, Ordering},
    };

    pub struct Mutex<T> {
        locked: AtomicBool,
        data: UnsafeCell<T>,
    }

    unsafe impl<T: Send> Send for Mutex<T> {}
    unsafe impl<T: Send> Sync for Mutex<T> {}

    pub struct MutexGuard<'a, T> {
        lock: &'a Mutex<T>,
    }

    impl<T> Mutex<T> {
        pub fn new(data: T) -> Self {
            Mutex {
                locked: AtomicBool::new(false),
                data: UnsafeCell::new(data),
            }
        }

        /// Returns `Ok(guard)` to mirror `std::sync::Mutex::lock`. Never poisons.
        pub fn lock(&self) -> Result<MutexGuard<'_, T>, core::convert::Infallible> {
            while self
                .locked
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
            {
                core::hint::spin_loop();
            }
            Ok(MutexGuard { lock: self })
        }
    }

    impl<'a, T> Deref for MutexGuard<'a, T> {
        type Target = T;
        fn deref(&self) -> &T {
            unsafe { &*self.lock.data.get() }
        }
    }

    impl<'a, T> DerefMut for MutexGuard<'a, T> {
        fn deref_mut(&mut self) -> &mut T {
            unsafe { &mut *self.lock.data.get() }
        }
    }

    impl<'a, T> Drop for MutexGuard<'a, T> {
        fn drop(&mut self) {
            self.lock.locked.store(false, Ordering::Release);
        }
    }

    // Mirror `std::sync::Mutex: Debug` so containers can derive Debug. Does not
    // lock (the spinlock has no `try_lock`, and locking in `fmt` could deadlock).
    impl<T> core::fmt::Debug for Mutex<T> {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Mutex").finish_non_exhaustive()
        }
    }
}

use azul_css::{
    dynamic_selector::{DynamicSelector, DynamicSelectorContext},
    props::basic::color::ColorU,
    system::SystemStyle,
    AzString, OptionString,
};

use crate::{
    dom::{Dom, NodeData, NodeType},
    refany::{OptionRefAny, RefAny},
    styled_dom::StyledDom,
};

// Type name constants for RefAny-based icon type detection in debug output
const IMAGE_ICON_DATA_TYPE_NAME: &str = "ImageIconData";
const FONT_ICON_DATA_TYPE_NAME: &str = "FontIconData";

// Icon Resolver Callback

/// Callback signature that resolves an `<icon>` DOM node into replacement DOM content.
///
/// Note: `icon_name` can be read via `original_icon_node.get_node_type()` (`NodeType::Icon(name)`).
///
/// # Arguments
///
/// * `icon_data` - Optional `RefAny` data looked up from the icon pack (`OptionRefAny::None` when no data was registered).
/// * `original_icon_node` - Borrowed reference to the original icon `NodeData` carrying inline attributes, styles, accessibility info, and `NodeType::Icon(name)`.
/// * `system_style` - Borrowed `SystemStyle` describing active platform theme, dark mode, accent colors, and metrics.
///
/// # Returns
///
/// Replacement `Dom` subtree rendered in place of the icon node (for example an SVG or image `Dom`, or `Dom::create_div()` as an empty fallback).
pub type IconResolverCallbackType = extern "C" fn(
    icon_data: OptionRefAny,
    original_icon_node: &NodeData,
    system_style: &SystemStyle,
) -> Dom;

/// Default icon resolver returning an empty `<div>` fallback.
#[must_use]
pub extern "C" fn default_icon_resolver(
    _icon_data: OptionRefAny,
    _original_icon_node: &NodeData,
    _system_style: &SystemStyle,
) -> Dom {
    Dom::create_div()
}

// Icon metadata: pairs artwork capabilities (`IconRecolor`) with requested `IconStyleOptions`.

/// Background color mode (light or dark) an icon's artwork was drawn for (distinct from app themes like `flat` or `flora`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub enum IconDesignedFor {
    /// Reads on either background (the default).
    #[default]
    Any,
    /// Drawn for a light background: dark ink.
    Light,
    /// Drawn for a dark background: light ink.
    Dark,
}

impl IconDesignedFor {
    /// Does artwork drawn for this mode read unchanged in the given mode?
    #[must_use]
    pub const fn suits(self, dark: bool) -> bool {
        match self {
            Self::Any => true,
            Self::Light => !dark,
            Self::Dark => dark,
        }
    }

    /// `light` / `dark` / `any` (ASCII case-insensitive), as the remap
    /// format spells it.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let name = name.trim();
        if name.eq_ignore_ascii_case("any") {
            Some(Self::Any)
        } else if name.eq_ignore_ascii_case("light") {
            Some(Self::Light)
        } else if name.eq_ignore_ascii_case("dark") {
            Some(Self::Dark)
        } else {
            None
        }
    }
}

/// Alternative icon specs for other color modes using the comma-separated fallback syntax of `Dom::create_icon`.
///
/// - The default resolver redirects to the variant for the active mode, supporting any registered image, font glyph, SVG, or DOM icon.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
#[repr(C)]
pub struct IconVariants {
    /// The artwork for the light mode.
    pub light: OptionString,
    /// The artwork for the dark mode.
    pub dark: OptionString,
    /// The artwork when the user asks for high contrast; beats the mode's.
    pub high_contrast: OptionString,
}

impl IconVariants {
    /// The variant spec for a mode: the high-contrast one first when high
    /// contrast is asked for and one is given, then the mode's own. `None`
    /// means "draw the icon itself". An empty or blank spec counts as absent.
    #[must_use]
    pub fn pick(&self, dark: bool, high_contrast: bool) -> Option<&AzString> {
        fn given(spec: &OptionString) -> Option<&AzString> {
            spec.as_ref().filter(|s| !s.as_str().trim().is_empty())
        }
        if high_contrast {
            if let Some(spec) = given(&self.high_contrast) {
                return Some(spec);
            }
        }
        if dark {
            given(&self.dark)
        } else {
            given(&self.light)
        }
    }
}

/// One entry of a palette remap: paint `from` is drawn as `to`. `to` may be
/// a `system:` colour token (`SystemColorRef::to_color_token`), resolved
/// against the mode the icon is drawn in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct IconColorMapping {
    /// Source color in SVG/icon artwork to replace.
    pub from: ColorU,
    /// Target replacement color.
    pub to: ColorU,
}

impl_option!(
    IconColorMapping,
    OptionIconColorMapping,
    [Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash]
);

impl_vec!(
    IconColorMapping,
    IconColorMappingVec,
    IconColorMappingVecDestructor,
    IconColorMappingVecDestructorType,
    IconColorMappingVecSlice,
    OptionIconColorMapping
);
impl_vec_clone!(
    IconColorMapping,
    IconColorMappingVec,
    IconColorMappingVecDestructor
);
impl_vec_debug!(IconColorMapping, IconColorMappingVec);
impl_vec_partialeq!(IconColorMapping, IconColorMappingVec);

/// One colour per mode. Either may be a `system:` colour token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct IconModeColors {
    /// Palette used in light mode windows.
    pub light: ColorU,
    /// Palette used in dark mode windows.
    pub dark: ColorU,
}

impl IconModeColors {
    /// The same color in both modes.
    #[must_use]
    pub const fn same(color: ColorU) -> Self {
        Self {
            light: color,
            dark: color,
        }
    }

    /// The color for the given mode.
    #[must_use]
    pub const fn for_mode(&self, dark: bool) -> ColorU {
        if dark {
            self.dark
        } else {
            self.light
        }
    }
}

/// How an icon's artwork may be recolored, never inferred automatically from the icon kind.
#[derive(Debug, Clone, PartialEq)]
#[repr(C, u8)]
// The C API's repr(C) recolor mode: boxing the palette would change its ABI.
#[allow(variant_size_differences)]
pub enum IconRecolor {
    /// The artwork follows the cascaded `color` of the `<icon>` node, like a
    /// font glyph (the font default). A tint request becomes that colour.
    CurrentColor,
    /// Monochrome ink on alpha: floods the requested tint (or text color for the opposite mode) through the artwork's alpha (`flood(c) composite(in)`), or draws unchanged without a tint.
    Mask,
    /// Multi-colour artwork whose listed paints are swapped when drawn
    /// (SVG). Tints are ignored.
    Palette(IconColorMappingVec),
    /// An explicit colour per mode: beats both the CSS `color` and a tint
    /// request (the remap file's `recolor: "#e6e6e6"`, design 9.1 pitfall 10).
    Fixed(IconModeColors),
    /// Never recoloured (the image default): full-colour artwork gets
    /// `variants`, never a tint.
    None,
}

/// Metadata for a registered icon (designed color mode, mode variants, and recoloring rule).
///
/// - Stored alongside the artwork in `ImageIconData::meta`, `FontIconData::meta`, and `SvgIconData::meta` in `azul_layout::icon`.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct IconMeta {
    /// Theme-specific variant specs (light, dark, high-contrast) resolving this icon.
    pub variants: IconVariants,
    /// Tinting or palette substitution policy applied when rendering the icon.
    pub recolor: IconRecolor,
    /// Target visual weight / contrast surface the source artwork was authored for.
    pub designed_for: IconDesignedFor,
    /// The artwork is one colour on alpha, so flooding it through its alpha
    /// recolours it without losing detail. Required for `CurrentColor` and
    /// `Fixed` on raster artwork; `Mask` implies it.
    pub monochrome: bool,
}

impl Default for IconMeta {
    /// Returns [`Self::for_image`] (never recolored).
    fn default() -> Self {
        Self::for_image()
    }
}

impl IconMeta {
    /// Creates default icon metadata for font icons, tinting the glyph to match the current text color.
    ///
    /// # Returns
    ///
    /// A new `IconMeta` instance initialized via `create_for_font` (for example `IconMeta::create_for_font(...)`).
    #[must_use]
    pub fn for_font() -> Self {
        Self {
            variants: IconVariants::default(),
            recolor: IconRecolor::CurrentColor,
            designed_for: IconDesignedFor::Any,
            monochrome: true,
        }
    }

    /// Creates default icon metadata for bitmap images, preserving original colors without recoloring.
    ///
    /// # Returns
    ///
    /// A new `IconMeta` instance initialized via `create_for_image` (for example `IconMeta::create_for_image(...)`).
    #[must_use]
    pub fn for_image() -> Self {
        Self {
            variants: IconVariants::default(),
            recolor: IconRecolor::None,
            designed_for: IconDesignedFor::Any,
            monochrome: false,
        }
    }

    /// Monochrome ink on alpha that a tint may flood (a symbolic PNG).
    ///
    /// # Returns
    ///
    /// A new `IconMeta` instance initialized via `create_for_mask` (for example `IconMeta::create_for_mask(...)`).
    #[must_use]
    pub fn for_mask() -> Self {
        Self {
            variants: IconVariants::default(),
            recolor: IconRecolor::Mask,
            designed_for: IconDesignedFor::Any,
            monochrome: true,
        }
    }

    /// Returns whether this icon is a monochrome alpha mask that can be tinted with text color.
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub const fn is_mask_artwork(&self) -> bool {
        self.monochrome || matches!(self.recolor, IconRecolor::Mask)
    }

    /// Replaces the icon's theme variant lookup specs and returns the updated metadata.
    ///
    /// # Arguments
    ///
    /// * `variants` - Variants parameter (`IconVariants`, passed as `IconVariants`).
    ///
    /// # Returns
    ///
    /// Updated `IconMeta` with `variants` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_variants(mut self, variants: IconVariants) -> Self {
        self.variants = variants;
        self
    }

    /// Sets the light-mode variant icon spec and returns the updated metadata.
    ///
    /// # Arguments
    ///
    /// * `spec` - Spec string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `IconMeta` with `light variant` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_light_variant(mut self, spec: impl Into<AzString>) -> Self {
        self.variants.light = OptionString::Some(spec.into());
        self
    }

    /// Sets the dark-mode variant icon spec and returns the updated metadata.
    ///
    /// # Arguments
    ///
    /// * `spec` - Spec string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `IconMeta` with `dark variant` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_dark_variant(mut self, spec: impl Into<AzString>) -> Self {
        self.variants.dark = OptionString::Some(spec.into());
        self
    }

    /// Sets the high-contrast variant icon spec and returns the updated metadata.
    ///
    /// # Arguments
    ///
    /// * `spec` - Spec string (for example `"Hello"`).
    ///
    /// # Returns
    ///
    /// Updated `IconMeta` with `high contrast variant` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_high_contrast_variant(mut self, spec: impl Into<AzString>) -> Self {
        self.variants.high_contrast = OptionString::Some(spec.into());
        self
    }

    /// Sets the tinting / recoloring policy and returns the updated metadata.
    ///
    /// # Arguments
    ///
    /// * `recolor` - Recolor parameter (`IconRecolor`, passed as `IconRecolor`).
    ///
    /// # Returns
    ///
    /// Updated `IconMeta` with `recolor` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_recolor(mut self, recolor: IconRecolor) -> Self {
        self.recolor = recolor;
        self
    }

    /// Sets the target surface polarity (`designed_for`) and returns the updated metadata.
    ///
    /// # Arguments
    ///
    /// * `designed_for` - Designed for parameter (`IconDesignedFor`, passed as `IconDesignedFor`).
    ///
    /// # Returns
    ///
    /// Updated `IconMeta` with `designed for` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_designed_for(mut self, designed_for: IconDesignedFor) -> Self {
        self.designed_for = designed_for;
        self
    }

    /// Marks whether the icon artwork should be flood-tinted through its alpha channel and returns the updated metadata.
    ///
    /// # Arguments
    ///
    /// * `monochrome` - Boolean flag controlling `monochrome` (`true` or `false`).
    ///
    /// # Returns
    ///
    /// Updated `IconMeta` with `monochrome` configured, allowing chained builder calls.
    #[must_use]
    pub const fn with_monochrome(mut self, monochrome: bool) -> Self {
        self.monochrome = monochrome;
        self
    }
}

// Icon Provider Inner (single mutex)

/// Inner data for `IconProviderHandle` - all fields behind single mutex
#[derive(Debug, Clone)]
pub struct IconProviderInner {
    /// Nested map: `pack_name` -> (`icon_name` -> `RefAny`), downcast by the resolver callback.
    pub icons: BTreeMap<String, BTreeMap<String, RefAny>>,
    /// The resolver callback
    pub resolver: IconResolverCallbackType,
    /// Pack names in the order they were first registered: the lookup order
    /// among packs of equal rank. A pack removed and registered again goes
    /// to the back.
    pub pack_order: Vec<String>,
    /// Pack ranks, lower searched first - a theme's index in the theme
    /// chain, so `icons/xyz/pink/` beats `icons/xyz/` beats the app's own
    /// packs. Packs without a rank are searched after every ranked pack.
    pub pack_ranks: BTreeMap<String, u32>,
    /// Per-pack conditions (`IconProviderHandle::set_pack_condition`): a pack participates in
    /// bare-name lookups only when all its conditions hold under the live selector context.
    pub pack_conditions: BTreeMap<String, Vec<IconRuleCondition>>,
    /// Remap rules, icon name (lowercase) -> its rules in the order they were
    /// added. See [`IconRemapRule`].
    pub remap: BTreeMap<String, Vec<IconRemapRule>>,
    /// The application's name, which `app=` rule terms compare against.
    pub app_name: String,
}

impl Default for IconProviderInner {
    fn default() -> Self {
        Self {
            icons: BTreeMap::new(),
            resolver: default_icon_resolver,
            pack_order: Vec::new(),
            pack_ranks: BTreeMap::new(),
            pack_conditions: BTreeMap::new(),
            remap: BTreeMap::new(),
            app_name: String::new(),
        }
    }
}

// User icon remap rules (`~/.azul/icons/remap.json` and per-theme tables).

/// One term of a rule's `apply-if` (the comma is AND).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IconRuleCondition {
    /// Dynamic-selector term (`theme=<name|light|dark>`, `mode=light|dark`, `os=<...>`,
    /// `contrast=high|normal`) evaluated with `DynamicSelector::matches`.
    Selector(DynamicSelector),
    /// `app=<name>`: the application's name (the executable's).
    App(String),
    /// A term nobody understands, kept for diagnostics. Never matches: a
    /// typo must not turn a rule unconditional.
    Never(String),
}

impl IconRuleCondition {
    /// Does this term hold under `context` for the application `app_name`?
    #[must_use]
    pub fn matches(&self, context: &DynamicSelectorContext, app_name: &str) -> bool {
        match self {
            Self::Selector(selector) => selector.matches(context),
            Self::App(app) => app.eq_ignore_ascii_case(app_name),
            Self::Never(_) => false,
        }
    }
}

/// Parse an `apply-if` string: comma-separated `key=value` terms, all of
/// which must hold. See [`IconRuleCondition`] for the keys. An empty string
/// is no condition at all.
#[must_use]
pub fn parse_icon_apply_if(apply_if: &str) -> Vec<IconRuleCondition> {
    use azul_css::dynamic_selector::{parse_os_at_rule_content, BoolCondition, ThemeCondition};

    let mode = |value: &str| {
        if value.eq_ignore_ascii_case("light") {
            Some(azul_css::dynamic_selector::ModeCondition::Light)
        } else if value.eq_ignore_ascii_case("dark") {
            Some(azul_css::dynamic_selector::ModeCondition::Dark)
        } else {
            None
        }
    };
    let mut conditions = Vec::new();
    for term in apply_if.split(',') {
        let term = term.trim();
        if term.is_empty() {
            continue;
        }
        let never = || IconRuleCondition::Never(term.to_string());
        let Some((key, value)) = term.split_once('=') else {
            conditions.push(never());
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            // `light` / `dark` are reserved for the mode (design 9.1
            // pitfall 5); any other name is an app theme in the chain.
            "theme" => conditions.push(IconRuleCondition::Selector(mode(value).map_or_else(
                || DynamicSelector::Theme(ThemeCondition::Custom(AzString::from(value))),
                DynamicSelector::Mode,
            ))),
            "mode" => conditions.push(mode(value).map_or_else(never, |m| {
                IconRuleCondition::Selector(DynamicSelector::Mode(m))
            })),
            "os" => match parse_os_at_rule_content(value) {
                Some(selectors) => conditions
                    .extend(selectors.into_iter().map(IconRuleCondition::Selector)),
                None => conditions.push(never()),
            },
            "contrast" => {
                let wanted = match value.to_ascii_lowercase().as_str() {
                    "high" | "more" => Some(BoolCondition::True),
                    "normal" | "no-preference" | "low" | "less" => Some(BoolCondition::False),
                    _ => None,
                };
                conditions.push(wanted.map_or_else(never, |w| {
                    IconRuleCondition::Selector(DynamicSelector::PrefersHighContrast(w))
                }));
            }
            "app" => conditions.push(IconRuleCondition::App(value.to_string())),
            _ => conditions.push(never()),
        }
    }
    conditions
}

/// One per-name remap rule: while every condition holds, the name is drawn
/// as `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconRemapRule {
    /// Theme directory the rule belongs to (`None` for the global table); applies while that
    /// theme is active in the chain, ranked ahead of global rules.
    pub theme: Option<String>,
    /// All must hold ([`parse_icon_apply_if`]).
    pub conditions: Vec<IconRuleCondition>,
    /// The icon spec the name is drawn as - a pack-qualified name the loader
    /// registered the rule's file under, or any spec.
    pub target: String,
}

/// The rank of a pack that was given none: after every ranked pack.
pub const ICON_PACK_UNRANKED: u32 = u32::MAX;

// Icon Provider Handle

/// C-ABI icon provider stored in `AppConfig` as a boxed `IconProviderInner`.
///
/// - Converted to `Arc<Mutex<IconProviderInner>>` and cloned to each window when `App::run()` starts.
/// - Stores icons in a nested `pack_name -> (icon_name -> RefAny)` map supporting multiple packs, bulk pack unregistration, and first-match-wins lookup.
#[repr(C)]
pub struct IconProviderHandle {
    /// Boxed inner provider wrapped in `ManuallyDrop` so deallocation is controlled solely by `Drop` (gated on `run_destructor`) across FFI wrappers.
    pub inner: ManuallyDrop<Box<IconProviderInner>>,
    /// Whether dropping this handle destroys the owned allocation (managed internally across copies and FFI calls).
    pub run_destructor: bool,
}

impl Clone for IconProviderHandle {
    fn clone(&self) -> Self {
        Self {
            inner: ManuallyDrop::new(Box::new((**self.inner).clone())),
            run_destructor: true,
        }
    }
}

impl Drop for IconProviderHandle {
    fn drop(&mut self) {
        // First drop (run_destructor still true) frees the Box and clears the flag
        // in the shared bytes; the codegen's redundant second drop sees false -> no-op.
        if self.run_destructor {
            self.run_destructor = false;
            unsafe {
                ManuallyDrop::drop(&mut self.inner);
            }
        }
    }
}

impl fmt::Debug for IconProviderHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let pack_count = self.inner.icons.len();
        let icon_count: usize = self.inner.icons.values().map(BTreeMap::len).sum();

        f.debug_struct("IconProviderHandle")
            .field("pack_count", &pack_count)
            .field("icon_count", &icon_count)
            .finish_non_exhaustive()
    }
}

impl Default for IconProviderHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl IconProviderInner {
    /// Insert (or replace) one icon. A pack seen for the first time joins
    /// the lookup order at the back; re-registering into a pack that already
    /// exists does not move it.
    pub fn insert_icon(&mut self, pack_name: &str, icon_name: &str, data: RefAny) {
        if !self.icons.contains_key(pack_name) {
            self.pack_order.retain(|p| p != pack_name);
            self.pack_order.push(pack_name.to_string());
        }
        self.icons
            .entry(pack_name.to_string())
            .or_default()
            .insert(icon_name.to_lowercase(), data);
    }

    /// Removes a pack while preserving its registration-order rank.
    pub fn remove_pack(&mut self, pack_name: &str) {
        self.icons.remove(pack_name);
        self.pack_order.retain(|p| p != pack_name);
    }

    /// The packs in lookup order: rank first (lower first, unranked last),
    /// then registration order, then name (only packs inserted around
    /// [`Self::insert_icon`] have no registration position).
    #[must_use]
    pub fn packs_in_lookup_order(&self) -> Vec<(&str, &BTreeMap<String, RefAny>)> {
        let mut packs: Vec<(u32, usize, &str, &BTreeMap<String, RefAny>)> = self
            .icons
            .iter()
            .map(|(name, pack)| {
                let rank = self
                    .pack_ranks
                    .get(name)
                    .copied()
                    .unwrap_or(ICON_PACK_UNRANKED);
                let registered = self
                    .pack_order
                    .iter()
                    .position(|p| p == name)
                    .unwrap_or(usize::MAX);
                (rank, registered, name.as_str(), pack)
            })
            .collect();
        packs.sort_by(|a, b| (a.0, a.1, a.2).cmp(&(b.0, b.1, b.2)));
        packs
            .into_iter()
            .map(|(_, _, name, pack)| (name, pack))
            .collect()
    }

    /// Returns `true` if `pack_name` participates in bare-name lookups under `context` (always
    /// `true` when unconditioned; requires all conditions and `Some(context)` otherwise).
    fn pack_takes_part(&self, pack_name: &str, context: Option<&DynamicSelectorContext>) -> bool {
        self.pack_conditions.get(pack_name).is_none_or(|conditions| {
            context.is_some_and(|ctx| conditions.iter().all(|c| c.matches(ctx, &self.app_name)))
        })
    }

    /// The first pack, in lookup order, that has `name_lower` and takes part
    /// under `context`.
    fn find_in_packs(
        &self,
        name_lower: &str,
        context: Option<&DynamicSelectorContext>,
    ) -> Option<(&str, &RefAny)> {
        self.packs_in_lookup_order()
            .into_iter()
            .filter(|(pack_name, _)| self.pack_takes_part(pack_name, context))
            .find_map(|(pack_name, pack)| pack.get(name_lower).map(|d| (pack_name, d)))
    }

    /// Resolves a comma-separated icon spec to registered icon data.
    ///
    /// Each entry is either a bare icon name (searched across packs by rank, then registration
    /// order) or `pack:icon`; the first matching entry wins. Icon names are case-insensitive and
    /// pack names are case-sensitive. Conditional packs are skipped without a window context;
    /// use [`Self::lookup_spec_in_context`] when a context is available.
    #[must_use]
    pub fn lookup_spec(&self, spec: &str) -> Option<RefAny> {
        self.lookup_spec_with(spec, None)
    }

    /// [`Self::lookup_spec`] with the packs' conditions evaluated under
    /// `context` (`None`: the conditional packs sit out).
    fn lookup_spec_with(
        &self,
        spec: &str,
        context: Option<&DynamicSelectorContext>,
    ) -> Option<RefAny> {
        // Check verbatim name first (names may contain ':', ',', or whitespace) before parsing spec syntax.
        let verbatim = spec.to_lowercase();
        if let Some((_, data)) = self.find_in_packs(&verbatim, context) {
            return Some(data.clone());
        }

        for entry in spec.split(',') {
            let entry = entry.trim();
            if entry.is_empty() {
                continue;
            }
            let (pack, name) = match entry.split_once(':') {
                Some((p, n)) => (Some(p.trim()), n.trim()),
                None => (None, entry),
            };
            let name_lower = name.to_lowercase();
            // Pack-qualified entries name their pack explicitly, bypassing pack conditions.
            let found = pack.map_or_else(
                || self.find_in_packs(&name_lower, context).map(|(_, d)| d),
                |p| self.icons.get(p).and_then(|pack| pack.get(&name_lower)),
            );
            if let Some(data) = found {
                return Some(data.clone());
            }
        }
        None
    }

    /// Add a remap rule for `icon_name` (case-insensitive), after the rules
    /// it already has.
    pub fn add_remap_rule(&mut self, icon_name: &str, rule: IconRemapRule) {
        self.remap
            .entry(icon_name.trim().to_lowercase())
            .or_default()
            .push(rule);
    }

    /// Returns the target data from the first matching remap rule for `name_lower`, ordered by
    /// theme-chain rank (global table last) and insertion order.
    fn remapped(&self, name_lower: &str, context: &DynamicSelectorContext) -> Option<RefAny> {
        let rules = self.remap.get(name_lower)?;
        let chain = context.theme_chain.as_ref();
        let mut ranked: Vec<(usize, usize, &IconRemapRule)> = rules
            .iter()
            .enumerate()
            .filter_map(|(index, rule)| {
                let rank = match &rule.theme {
                    None => chain.len(),
                    Some(theme) => chain.iter().position(|live| live.as_str() == theme.as_str())?,
                };
                Some((rank, index, rule))
            })
            .collect();
        ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
        ranked
            .into_iter()
            .filter(|(_, _, rule)| {
                rule.conditions
                    .iter()
                    .all(|c| c.matches(context, &self.app_name))
            })
            .find_map(|(_, _, rule)| self.lookup_spec_with(&rule.target, Some(context)))
    }

    /// Resolves `spec` under `context`, checking remap rules ahead of the spec's fallback list
    /// and evaluating pack conditions against the live window context.
    #[must_use]
    pub fn lookup_spec_in_context(
        &self,
        spec: &str,
        context: &DynamicSelectorContext,
    ) -> Option<RefAny> {
        if !self.remap.is_empty() {
            let verbatim = spec.trim().to_lowercase();
            if let Some(data) = self.remapped(&verbatim, context) {
                return Some(data);
            }
            for entry in spec.split(',') {
                let entry = entry.trim();
                if entry.is_empty() {
                    continue;
                }
                if let Some(data) = self.remapped(&entry.to_lowercase(), context) {
                    return Some(data);
                }
            }
        }
        self.lookup_spec_with(spec, Some(context))
    }
}

impl IconProviderHandle {
    /// Creates an empty icon provider with the default resolver.
    ///
    /// # Returns
    ///
    /// A newly constructed `IconProviderHandle` instance ready for configuration or use.
    #[must_use]
    pub fn new() -> Self {
        Self::with_resolver(default_icon_resolver)
    }

    /// Creates an icon provider with a custom resolver callback.
    ///
    /// # Arguments
    ///
    /// * `resolver` - Callback of type `IconResolverCallbackType` invoked by `IconProviderHandle::with_resolver` (`IconResolverCallbackType` callback wrapper).
    ///
    /// # Returns
    ///
    /// A new `IconProviderHandle` instance initialized via `with_resolver` (for example `IconProviderHandle::with_resolver(...)`).
    pub fn with_resolver(resolver: IconResolverCallbackType) -> Self {
        Self {
            inner: ManuallyDrop::new(Box::new(IconProviderInner {
                resolver,
                ..IconProviderInner::default()
            })),
            run_destructor: true,
        }
    }

    /// Convert this handle into an Arc<Mutex<IconProviderInner>> for use in windows.
    ///
    /// This consumes the Box and creates an Arc. Called by `App::run()` to create
    /// the shared icon provider that gets cloned to each window.
    pub(crate) fn into_shared(mut self) -> Arc<Mutex<IconProviderInner>> {
        // Take the Box out and disarm our Drop so it doesn't free the moved-out
        // allocation (ManuallyDrop::take leaves `inner` logically uninitialized).
        let inner = unsafe { ManuallyDrop::take(&mut self.inner) };
        self.run_destructor = false;
        Arc::new(Mutex::new(*inner))
    }

    /// Sets the resolver callback for this icon provider.
    ///
    /// # Arguments
    ///
    /// * `resolver` - Callback of type `IconResolverCallbackType` invoked by `IconProviderHandle::set_resolver` (`IconResolverCallbackType` callback wrapper).
    pub fn set_resolver(&mut self, resolver: IconResolverCallbackType) {
        self.inner.resolver = resolver;
    }

    /// Registers an icon in `pack_name` under `icon_name`, creating the pack if needed.
    ///
    /// # Arguments
    ///
    /// * `pack_name` - Pack name string (for example `"Hello"`).
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    pub fn register_icon(&mut self, pack_name: &str, icon_name: &str, data: RefAny) {
        self.inner.insert_icon(pack_name, icon_name, data);
    }

    /// Removes `icon_name` from `pack_name`.
    ///
    /// # Arguments
    ///
    /// * `pack_name` - Pack name string (for example `"Hello"`).
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    pub fn unregister_icon(&mut self, pack_name: &str, icon_name: &str) {
        let now_empty = self.inner.icons.get_mut(pack_name).is_some_and(|pack| {
            pack.remove(&icon_name.to_lowercase());
            pack.is_empty()
        });
        if now_empty {
            self.inner.remove_pack(pack_name);
        }
    }

    /// Removes all icons in `pack_name`.
    ///
    /// # Arguments
    ///
    /// * `pack_name` - Pack name string (for example `"Hello"`).
    pub fn unregister_pack(&mut self, pack_name: &str) {
        self.inner.remove_pack(pack_name);
    }

    /// Sets the search priority (`rank`) for `pack_name`.
    /// Lower ranks are searched first, equal ranks follow registration order, and unranked packs are searched last.
    ///
    /// # Arguments
    ///
    /// * `pack_name` - Pack name string (for example `"Hello"`).
    /// * `rank` - Rank value as `u32` (for example `0` or `1`).
    pub fn set_pack_rank(&mut self, pack_name: &str, rank: u32) {
        self.inner.pack_ranks.insert(pack_name.to_string(), rank);
    }

    /// Restricts unqualified icon lookups for `pack_name` to contexts where `apply_if` matches (empty removes the condition).
    ///
    /// Conditions use comma-separated `key=value` terms where all terms must match (such as `theme=flora`, `mode=dark`, `os=...`, `contrast=high`, or `app=...`).
    /// Unrecognized terms evaluate to `false`, pack-qualified lookups (`pack:name`) bypass conditions, and lookups without a window context skip conditional packs.
    ///
    /// # Arguments
    ///
    /// * `pack_name` - Pack name string (for example `"Hello"`).
    /// * `apply_if` - Apply if string (for example `"Hello"`).
    pub fn set_pack_condition(&mut self, pack_name: &str, apply_if: &str) {
        let conditions = parse_icon_apply_if(apply_if);
        if conditions.is_empty() {
            self.inner.pack_conditions.remove(pack_name);
        } else {
            self.inner
                .pack_conditions
                .insert(pack_name.to_string(), conditions);
        }
    }

    /// Adds a global remap rule that renders `icon_name` as `target_spec` while `apply_if` matches (empty applies unconditionally).
    /// Rules are evaluated in insertion order against the live window context, and the first matching target wins.
    ///
    /// # Arguments
    ///
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    /// * `apply_if` - Apply if string (for example `"Hello"`).
    /// * `target_spec` - Target spec string (for example `"Hello"`).
    pub fn add_icon_remap_rule(&mut self, icon_name: &str, apply_if: &str, target_spec: &str) {
        self.inner.add_remap_rule(
            icon_name,
            IconRemapRule {
                theme: None,
                conditions: parse_icon_apply_if(apply_if),
                target: target_spec.to_string(),
            },
        );
    }

    /// Adds an icon remap rule scoped to `theme`, matching while that theme is in the window's active theme chain.
    /// Rules for earlier themes in the chain take precedence over later themes and global rules.
    ///
    /// # Arguments
    ///
    /// * `theme` - Theme string (for example `"Hello"`).
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    /// * `apply_if` - Apply if string (for example `"Hello"`).
    /// * `target_spec` - Target spec string (for example `"Hello"`).
    pub fn add_theme_icon_remap_rule(
        &mut self,
        theme: &str,
        icon_name: &str,
        apply_if: &str,
        target_spec: &str,
    ) {
        self.inner.add_remap_rule(
            icon_name,
            IconRemapRule {
                theme: Some(theme.to_string()),
                conditions: parse_icon_apply_if(apply_if),
                target: target_spec.to_string(),
            },
        );
    }

    /// Sets the application name matched by `app=` terms in icon remap and pack conditions.
    ///
    /// # Arguments
    ///
    /// * `app_name` - App name string (for example `"Hello"`).
    pub fn set_app_name(&mut self, app_name: &str) {
        self.inner.app_name = app_name.to_string();
    }

    /// Look up an icon across all packs in lookup order, returning the pack
    /// name and data reference (first match wins; without a window context,
    /// so a conditional pack sits out)
    fn lookup_with_pack(&self, icon_name: &str) -> Option<(&str, &RefAny)> {
        self.inner.find_in_packs(&icon_name.to_lowercase(), None)
    }

    /// Looks up `icon_name` across all packs and returns the first match.
    ///
    /// # Arguments
    ///
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    ///
    /// # Returns
    ///
    /// `OptionRefAny::Some(RefAny)` when available, or `OptionRefAny::None` if absent.
    #[must_use]
    pub fn lookup(&self, icon_name: &str) -> Option<RefAny> {
        self.inner.lookup_spec(icon_name)
    }

    /// Returns whether `icon_name` exists in any pack.
    ///
    /// # Arguments
    ///
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    ///
    /// # Returns
    ///
    /// `true` if the condition holds, or `false` otherwise.
    #[must_use]
    pub fn has_icon(&self, icon_name: &str) -> bool {
        self.inner.lookup_spec(icon_name).is_some()
    }

    /// List all pack names
    #[must_use]
    pub fn list_packs(&self) -> Vec<String> {
        self.inner.icons.keys().cloned().collect()
    }

    /// List all icon names in a specific pack
    #[must_use]
    pub fn list_icons_in_pack(&self, pack_name: &str) -> Vec<String> {
        self.inner
            .icons
            .get(pack_name)
            .map(|pack| pack.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Returns a debug description of the resolved entry for `icon_name`.
    ///
    /// # Arguments
    ///
    /// * `icon_name` - Symbolic icon identifier resolved by the active `IconProvider` (for example `"folder-open"`).
    ///
    /// # Returns
    ///
    /// Computed `String` result (for example `"Hello"`).
    #[allow(clippy::used_underscore_binding)] // intentional `_`-prefix (FFI/api.json pub field, or cfg-gated binding); access is deliberate
    #[must_use]
    pub fn debug_lookup(&self, icon_name: &str) -> AzString {
        use core::fmt::Write;

        let icon_name_lower = icon_name.to_lowercase();

        let mut result =
            format!("Debug lookup for icon '{icon_name}' (normalized: '{icon_name_lower}'):\n");

        // Report registered packs
        let _ = writeln!(result, "  Total packs: {}", self.inner.icons.len());
        for (pack_name, pack) in &self.inner.icons {
            let _ = writeln!(result, "    Pack '{}': {} icons", pack_name, pack.len());
            for name in pack.keys() {
                let _ = writeln!(result, "      - {name}");
            }
        }

        // Find the icon using shared lookup helper
        match self.lookup_with_pack(icon_name) {
            Some((pack, data)) => {
                let _ = writeln!(result, "\n  FOUND in pack '{pack}'");
                let type_name = data.get_type_name();
                let _ = writeln!(result, "  RefAny type_name: '{}'", type_name.as_str());

                let debug_info = data.sharing_info.debug_get_refcount_copied();
                let _ = writeln!(
                    result,
                    "  RefAny size: {} bytes",
                    debug_info._internal_layout_size
                );

                let type_str = type_name.as_str();
                if type_str.contains(IMAGE_ICON_DATA_TYPE_NAME) {
                    result.push_str("  RefAny type: ImageIconData (image-based icon)\n");
                } else if type_str.contains(FONT_ICON_DATA_TYPE_NAME) {
                    result.push_str("  RefAny type: FontIconData (font-based icon)\n");
                } else {
                    let _ = writeln!(result, "  RefAny type: UNKNOWN ('{type_str}')");
                }
            }
            None => {
                result.push_str("\n  NOT FOUND in any pack\n");
            }
        }

        AzString::from(result)
    }
}

/// Thread-safe icon provider for use in windows.
///
/// This is created from `IconProviderHandle::into_shared()` in `App::run()`
/// and cloned to each window.
#[derive(Debug, Clone)]
pub struct SharedIconProvider {
    inner: Arc<Mutex<IconProviderInner>>,
    /// Resolution cache shared across clones of this provider.
    cache: Arc<Mutex<IconResolutionCache>>,
}

/// Maximum cached resolutions; overflows flush the cache so the next frame refills with live icons.
const ICON_CACHE_CAP: usize = 512;

/// One cached resolution. `original`/`original_styled` are the KEY (together
/// with the spec, the map key one level up); `resolution` is the value.
#[derive(Debug)]
struct IconCacheEntry {
    /// Original icon node before resolution (included in the cache key so inline styles stay distinct).
    original: NodeData,
    /// The resolved replacement, spliced in whole. A `Dom` rather than a
    /// flattened single node: an icon may be an arbitrary styled subtree.
    resolution: Dom,
}

/// See the module-level `# Caching` section.
#[derive(Debug, Default)]
struct IconResolutionCache {
    /// The `SystemStyle` every entry was resolved under. A mismatch flushes:
    /// resolvers read the style (theme, tint, grayscale), so entries from
    /// another style are wrong, not merely stale.
    system_style: Option<SystemStyle>,
    /// Selector context subset used by remap rules (omits viewport metrics so resizes do not flush the cache).
    rule_context: Option<DynamicSelectorContext>,
    /// Cached entries grouped by icon spec.
    entries: BTreeMap<String, Vec<IconCacheEntry>>,
    /// Total entry count across all specs (the map holds vecs, so `len()` of
    /// the map alone cannot enforce [`ICON_CACHE_CAP`]).
    total: usize,
}

impl SharedIconProvider {
    /// Create from an `IconProviderHandle` (consumes the handle)
    #[must_use]
    pub fn from_handle(handle: IconProviderHandle) -> Self {
        Self {
            inner: handle.into_shared(),
            cache: Arc::new(Mutex::new(IconResolutionCache::default())),
        }
    }

    /// Registers or replaces an icon on a live shared provider and flushes the resolution cache
    /// so theme-dependent updates take effect immediately.
    pub fn register_icon(&self, pack_name: &str, icon_name: &str, data: RefAny) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.insert_icon(pack_name, icon_name, data);
        }
        if let Ok(mut cache) = self.cache.lock() {
            cache.entries.clear();
            cache.total = 0;
            // The next batch re-validates against whatever it carries.
            cache.system_style = None;
            cache.rule_context = None;
        }
    }

    /// Flushes the cache when `system_style` or `rule_context` changes (called once per pass).
    fn validate_cache(&self, system_style: &SystemStyle, rule_context: &DynamicSelectorContext) {
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        let same_style = cache.system_style.as_ref() == Some(system_style);
        let same_rules = cache.rule_context.as_ref() == Some(rule_context);
        if !(same_style && same_rules) {
            cache.entries.clear();
            cache.total = 0;
            cache.system_style = Some(system_style.clone());
            cache.rule_context = Some(rule_context.clone());
        }
    }

    /// Cache hit test. `None` = miss (resolve for real, then
    /// [`Self::store_resolution`]).
    fn cached_resolution(&self, spec: &str, node: &NodeData) -> Option<Dom> {
        let cache = self.cache.lock().ok()?;
        cache
            .entries
            .get(spec)?
            .iter()
            .find_map(|e| (e.original == *node).then(|| e.resolution.clone()))
    }

    /// Insert a freshly-resolved entry, flushing everything first if the cap
    /// is reached (see [`ICON_CACHE_CAP`]).
    fn store_resolution(&self, spec: &str, node: &NodeData, resolution: &Dom) {
        let Ok(mut cache) = self.cache.lock() else {
            return;
        };
        if cache.total >= ICON_CACHE_CAP {
            cache.entries.clear();
            cache.total = 0;
        }
        cache
            .entries
            .entry(spec.to_string())
            .or_default()
            .push(IconCacheEntry {
                original: node.clone(),
                resolution: resolution.clone(),
            });
        cache.total += 1;
    }

    /// Resolve an icon to a `StyledDom` using the registered callback, the
    /// remap rules evaluated against the context `system_style` alone implies
    /// (no window). See [`Self::resolve_in_context`].
    #[must_use]
    pub fn resolve(
        &self,
        original_icon_node: &NodeData,
        icon_name: &str,
        system_style: &SystemStyle,
    ) -> Dom {
        let rule_context = icon_rule_context(system_style, None);
        self.resolve_in_context(original_icon_node, icon_name, system_style, &rule_context)
    }

    /// Resolve an icon: remap rules evaluated against `rule_context` (the
    /// live window's), then the spec's own fallback list, then the resolver.
    #[must_use]
    pub fn resolve_in_context(
        &self,
        original_icon_node: &NodeData,
        icon_name: &str,
        system_style: &SystemStyle,
        rule_context: &DynamicSelectorContext,
    ) -> Dom {
        let (resolver, lookup_result) = {
            let Ok(guard) = self.inner.lock() else {
                return Dom::create_div();
            };

            let resolver = guard.resolver;
            let lookup_result = guard.lookup_spec_in_context(icon_name, rule_context);

            (resolver, lookup_result)
        };

        resolver(lookup_result.into(), original_icon_node, system_style)
    }

    /// Memoized wrapper around [`Self::resolve_in_context`] keyed by `(spec, icon node)`; style
    /// and rule context changes flush the cache via `validate_cache`.
    #[must_use]
    fn resolve_cached(
        &self,
        original_icon_node: &NodeData,
        icon_name: &str,
        system_style: &SystemStyle,
        rule_context: &DynamicSelectorContext,
    ) -> Dom {
        if let Some(hit) = self.cached_resolution(icon_name, original_icon_node) {
            return hit;
        }
        let resolved =
            self.resolve_in_context(original_icon_node, icon_name, system_style, rule_context);
        self.store_resolution(icon_name, original_icon_node, &resolved);
        resolved
    }

    /// Look up an icon by spec (bare name, `pack:name`, or a comma-separated
    /// fallback list of either form; first match wins)
    #[must_use]
    pub fn lookup(&self, icon_name: &str) -> Option<RefAny> {
        self.inner
            .lock()
            .ok()
            .and_then(|guard| guard.lookup_spec(icon_name))
    }

    /// Check if an icon spec resolves
    #[must_use]
    pub fn has_icon(&self, icon_name: &str) -> bool {
        self.inner
            .lock()
            .map(|guard| guard.lookup_spec(icon_name).is_some())
            .unwrap_or(false)
    }
}

// Icon Resolution in the Dom tree

/// Maximum nested icon-to-icon resolutions before halting to break cyclic resolvers.
const MAX_ICON_INDIRECTION: usize = 8;

/// Replaces each `NodeType::Icon` node in `dom` using the registered resolver before cascade.
///
/// Running on `Dom` (prior to flattening into a `StyledDom` DFS arena) allows resolvers to splice
/// arbitrary styled subtrees and avoids running throwaway cascades or invalidating property caches.
pub fn resolve_icons_in_dom(
    dom: &mut Dom,
    provider: &SharedIconProvider,
    system_style: &SystemStyle,
) {
    resolve_icons_in_dom_with_context(dom, provider, system_style, None);
}

/// Resolves `<icon>` nodes under a window's selector context (`None` derives the context from
/// `system_style`), providing window theme mode and live `apply-if` remap evaluation.
pub fn resolve_icons_in_dom_with_context(
    dom: &mut Dom,
    provider: &SharedIconProvider,
    system_style: &SystemStyle,
    context: Option<&DynamicSelectorContext>,
) {
    let rule_context = icon_rule_context(system_style, context);
    let in_window_mode = style_in_window_mode(system_style, &rule_context);
    let system_style = in_window_mode.as_ref().unwrap_or(system_style);
    // A change of either (theme flip, tint, grayscale, theme chain)
    // invalidates every cached resolution. Checked once per pass, not once
    // per icon.
    provider.validate_cache(system_style, &rule_context);
    resolve_icons_in_dom_inner(dom, provider, system_style, &rule_context);
}

/// Extracts the selector-context fields read by icon remap rules (mode, theme chain, OS, desktop,
/// contrast), omitting viewport dimensions so window resizes do not flush the resolution cache.
fn icon_rule_context(
    system_style: &SystemStyle,
    context: Option<&DynamicSelectorContext>,
) -> DynamicSelectorContext {
    let mut rules = DynamicSelectorContext::from_system_style(system_style);
    if let Some(live) = context {
        rules.os = live.os;
        rules.os_version = live.os_version;
        rules.desktop_env = live.desktop_env;
        rules.de_version = live.de_version;
        rules.mode = live.mode;
        rules.theme_chain = live.theme_chain.clone();
        rules.prefers_high_contrast = live.prefers_high_contrast;
        rules.system_colors = live.system_colors;
    }
    rules
}

/// `system_style` in the mode (and contrast) `context` evaluates, when that
/// differs from the style's own: the palette of that mode, `theme` set to
/// it. `None` when the style already matches, the usual case.
fn style_in_window_mode(
    system_style: &SystemStyle,
    context: &DynamicSelectorContext,
) -> Option<SystemStyle> {
    use azul_css::{dynamic_selector::ThemeCondition, system::DarkLightMode};

    let mode = context.mode;
    if system_style.mode == mode
        && system_style.prefers_high_contrast == context.prefers_high_contrast
    {
        return None;
    }
    let mut in_mode = system_style.clone();
    in_mode.colors = system_style.colors_for_theme(mode);
    in_mode.mode = mode;
    in_mode.prefers_high_contrast = context.prefers_high_contrast;
    Some(in_mode)
}

/// Resolves all `<icon>` nodes in `dom` and runs the CSS cascade in one step.
///
/// Icon resolution must precede the cascade so subtree replacements can be spliced into the tree
/// before `StyledDom` flattens nodes into a DFS arena.
#[must_use]
pub fn styled_dom_resolving_icons(
    dom: Dom,
    provider: &SharedIconProvider,
    system_style: &SystemStyle,
) -> StyledDom {
    styled_dom_resolving_icons_with_context(dom, provider, system_style, None)
}

/// [`styled_dom_resolving_icons`], cascading under a known window context.
///
/// The context reaches the first cascade (`StyledDom::create_with_context`),
/// so the funnel's later context offer is a no-op rather than a re-cascade.
#[must_use]
pub fn styled_dom_resolving_icons_with_context(
    dom: Dom,
    provider: &SharedIconProvider,
    system_style: &SystemStyle,
    context: Option<DynamicSelectorContext>,
) -> StyledDom {
    styled_dom_resolving_icons_with_user_sheets(dom, provider, system_style, context, &[])
}

/// Like [`styled_dom_resolving_icons_with_context`], applying user-origin stylesheets via
/// `StyledDom::create_from_dom_with_user_sheets`.
#[must_use]
pub fn styled_dom_resolving_icons_with_user_sheets(
    mut dom: Dom,
    provider: &SharedIconProvider,
    system_style: &SystemStyle,
    context: Option<DynamicSelectorContext>,
    user_sheets: &[azul_css::css::Css],
) -> StyledDom {
    resolve_icons_in_dom_with_context(&mut dom, provider, system_style, context.as_ref());
    StyledDom::create_from_dom_with_user_sheets(dom, context, user_sheets)
}

/// The private dataset behind [`Dom::create_icon_view`]: the spec that view
/// renders right now. Public because the swap API downcasts it - see
/// `CallbackInfo::set_icon`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconViewState {
    /// An icon spec, i.e. a comma-separated fallback chain exactly as
    /// `Dom::create_icon` takes ("system:titlebar-close,close").
    pub spec: AzString,
    /// The icon's own style, a declaration list as `Dom::with_css` takes it
    /// (`Dom::create_icon_view_with_css`); empty for none. It stays when the
    /// spec is swapped.
    pub css: AzString,
}

/// Shared implementation of [`Dom::create_icon_view`].
#[must_use]
#[cfg(feature = "css_parser")]
pub(crate) fn icon_view(spec: impl Into<AzString>, css: impl Into<AzString>) -> Dom {
    let dataset = RefAny::new(IconViewState {
        spec: spec.into(),
        css: css.into(),
    });
    Dom::create_virtual_view(
        dataset.clone(),
        crate::callbacks::VirtualViewCallback::create(render_icon_view),
    )
    // Share the dataset RefAny so live spec updates propagate to the VirtualView callback.
    .with_dataset(OptionRefAny::Some(dataset))
    // Default to inline-block with hidden overflow so icons lay out inline without scrollbars; caller CSS still overrides.
    .with_css("display: inline-block; overflow: hidden;")
}

/// [`icon_view`]'s callback: render the spec the dataset currently holds.
#[cfg(feature = "css_parser")]
extern "C" fn render_icon_view(
    mut data: RefAny,
    info: crate::callbacks::VirtualViewCallbackInfo,
) -> crate::callbacks::VirtualViewReturn {
    use crate::geom::{LogicalPosition, LogicalRect, LogicalSize};

    let (spec, css) = match data.downcast_ref::<IconViewState>() {
        // Foreign dataset payload: return empty VirtualViewReturn rather than bogus bounds.
        None => return crate::callbacks::VirtualViewReturn::default(),
        Some(state) => (state.spec.clone(), state.css.clone()),
    };
    let dom = if css.as_str().trim().is_empty() {
        Dom::create_icon(spec)
    } else {
        Dom::create_icon(spec).with_css(css.as_str())
    };

    // Measure resolved icon against view bounds (or `UNCONSTRAINED` if collapsed to zero).
    let bounds = info.bounds.get_logical_size();
    let available = if bounds.width > 0.0 && bounds.height > 0.0 {
        bounds
    } else {
        LogicalSize::new(UNCONSTRAINED, UNCONSTRAINED)
    };
    let measured = info.measure_dom(dom.clone(), available);
    // Fall back to current bounds if measurement returns zero.
    let size = if measured.width > 0.0 && measured.height > 0.0 {
        measured
    } else {
        bounds
    };

    let rect = LogicalRect::new(LogicalPosition::zero(), size);
    // An icon does not scroll, so all three rects are the same box.
    crate::callbacks::VirtualViewReturn::with_dom(dom, rect, rect)
}

/// Fallback constraint size when measuring an icon inside zero-sized bounds (avoids NaN or wrapping).
const UNCONSTRAINED: f32 = 4096.0;

/// The recursive half of [`resolve_icons_in_dom`].
fn resolve_icons_in_dom_inner(
    dom: &mut Dom,
    provider: &SharedIconProvider,
    system_style: &SystemStyle,
    rule_context: &DynamicSelectorContext,
) {
    // Iterate resolution for chained icon aliases, bounded by self-reference checks and MAX_ICON_INDIRECTION.
    let mut seen = 0;
    while let Some(spec) = icon_spec_of(dom) {
        if seen >= MAX_ICON_INDIRECTION {
            break;
        }
        let replacement =
            provider.resolve_cached(&dom.root, spec.as_str(), system_style, rule_context);
        if icon_spec_of(&replacement).as_ref().map(AzString::as_str) == Some(spec.as_str()) {
            // Resolves to itself: replacing would spin.
            break;
        }
        // Replace the node subtree (dropping raw <icon> text) while prepending original scoped stylesheets so replacement styles still take precedence.
        let mut css = dom.css.clone().into_library_owned_vec();
        let mut replacement = replacement;
        css.extend(replacement.css.clone().into_library_owned_vec());
        replacement.css = css.into();
        // Preserve node identity (callbacks, id, classes, tab index) across replacement.
        replacement.root.carry_identity_from(&dom.root);
        *dom = replacement;
        seen += 1;
    }

    for child in dom.children.as_mut() {
        resolve_icons_in_dom_inner(child, provider, system_style, rule_context);
    }
}

/// Returns the icon spec for an icon node, falling back to direct text child content when the node name is empty.
fn icon_spec_of(dom: &Dom) -> Option<AzString> {
    let NodeType::Icon(name) = dom.root.get_node_type() else {
        return None;
    };
    let name = name.as_str();
    if !name.is_empty() {
        return Some(AzString::from(name));
    }

    let mut derived = alloc::string::String::new();
    for child in dom.children.as_ref() {
        if let NodeType::Text(t) = child.root.get_node_type() {
            derived.push_str(t.as_str());
        }
    }
    let derived = derived.trim();
    if derived.is_empty() {
        None
    } else {
        Some(AzString::from(derived))
    }
}

// FFI Option Types

impl_option!(IconProviderHandle, OptionIconProviderHandle, [Clone]);

#[cfg(test)]
#[path = "icon_test.rs"]
mod icon_test;
