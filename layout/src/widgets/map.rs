//! AzulMaps map widget. The P3 goal-app's central primitive.
//!
//! Architecture (per the user's design in MOBILE_SESSION_LOG and the
//! follow-up clarification):
//!
//! - **Widget, not a NodeType.** `MapWidget` builds a regular `<div>` that owns a `MapTileCache`
//!   `RefAny` dataset. The cache holds decoded SVG bytes per `MapTileId`; the dataset is the unit
//!   of persistence across relayout.
//! - **Tile cache survives relayout** via a `DatasetMergeCallback`. Every relayout creates a fresh
//!   `MapTileCache` skeleton; the merge callback transfers all `Ready` / `Pending` entries from the
//!   old dataset into the new one, so in-flight fetches and already-decoded SVGs aren't dropped.
//! - **VirtualView drives lazy rendering.** The widget's body is a `VirtualView` callback that:
//!     1. Computes which tile XYZs are visible from the current viewport + viewport size.
//!     2. For each visible tile not yet in the cache, marks it `Pending` and (eventually) enqueues
//!        an HTTP fetch.
//!     3. Returns a `Dom` whose children are one `<div>` per visible tile (keyed by its tile),
//!        positioned in screen space, then the decluttered labels. Each tile div holds the
//!        tile's DRAWING - the image and labels the fetch worker made of it
//!        (`draw_tile_svg`, off the UI thread) - or a placeholder while the fetch is in
//!        flight. The render parses nothing and rasterises nothing.
//! - **MVT + MapCSS → SVG → DOM.** The decode pipeline (MVT protobuf bytes + a MapCSS stylesheet →
//!   an `<svg>` tree → the framework's existing svg-to-dom path) lands in a follow-up tick. This
//!   tick provides the widget shell + the dataset / merge-callback / virtual- view wiring; tiles
//!   render as empty placeholders.
//! - **Geolocation dot composes on top.** Users stack a normal child `Dom` (with a
//!   `NodeType::GeolocationProbe` deeper in the subtree) on top of the map widget - the widget
//!   doesn't bake in any geolocation feature itself.
//!
//! Compile gate: no new HTTP / MVT / proj4 dependencies in this tick.
//! Those land alongside the actual decode pipeline.

use alloc::{collections::btree_map::BTreeMap, sync::Arc};

use azul_core::{
    callbacks::{VirtualViewCallback, VirtualViewCallbackInfo, VirtualViewReturn},
    dom::{DatasetMergeCallbackType, Dom, OptionDom},
    refany::{OptionRefAny, RefAny},
    resources::ImageRef,
};
use azul_css::{
    dynamic_selector::{CssPropertyWithConditionsVec, OptionCssPropertyWithConditionsVec},
    AzString,
};
use azul_css::system::DarkLightMode;

pub mod overlay;
pub mod labels;
#[cfg(feature = "std")]
pub mod disk_cache;
#[cfg(test)]
mod label_placement_tests;
#[cfg(test)]
mod stand_in_tests;
#[cfg(test)]
mod ground_tests;
#[cfg(test)]
mod disk_cache_tests;
#[cfg(test)]
mod seed_tests;
#[cfg(test)]
mod camera_update_tests;
pub use overlay::{
    MapLatLonVec, MapLatLonVecDestructor, MapLatLonVecDestructorType, MapLatLonVecSlice,
    MapLineDash, MapMarker, MapOverlay, MapOverlayVec, MapOverlayVecDestructor, MapOverlayVecDestructorType,
    MapOverlayVecSlice, MapPolygon, MapPolyline, OptionMapLatLon, OptionMapOverlay, OverlayCache,
};

// ────────── POD types (api.json + codegen surface) ─────────────────────

/// Identity of one tile in a tiled-map XYZ scheme. Matches Leaflet /
/// `OpenLayers` / Mapbox conventions (Web Mercator, origin top-left).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(C)]
pub struct MapTileId {
    /// Zoom level. `0` = whole world in one tile, `~14` = street level
    /// for vector tiles, `~19` for raster.
    pub z: u8,
    /// Tile column at this zoom.
    pub x: u32,
    /// Tile row at this zoom.
    pub y: u32,
}

/// Configuration of one map tile layer - usually the base raster /
/// vector layer. Additional layers (heatmaps, custom `GeoJSON`) compose
/// as further `MapWidget` instances stacked atop.
#[derive(Debug, Clone, PartialEq, Eq)]
#[repr(C)]
pub struct MapTileLayer {
    /// `{z}` / `{x}` / `{y}` placeholders are substituted at fetch
    /// time. Matches Leaflet's `tileLayer(url_template)`.
    pub url_template: AzString,
    /// Attribution string the user must display (`ODbL` "(C) OpenStreetMap
    /// contributors" or similar). Most providers require it.
    pub attribution: AzString,
    /// MapCSS-style stylesheet driving per-layer fill / stroke /
    /// stroke-width. Empty = use the built-in default palette. Each
    /// rule is `selector { fill: ...; stroke: ...; stroke-width: ...; }`
    /// where the selector's trailing token is matched against the MVT
    /// layer name (e.g. `water { fill: #9ecae1; }`, `.buildings { ... }`).
    /// Parsed by `azul_dll::desktop::extra::map`'s tile decoder.
    pub style_css: AzString,
    /// The look: a built-in preset, `System` (follows the window's light /
    /// dark theme), or `Custom` (your `style_css`). A non-empty `style_css`
    /// always wins over a preset. See `MapTheme`.
    pub theme: MapTheme,
    /// Minimum integer zoom this layer supports.
    pub min_zoom: u8,
    /// Maximum integer zoom this layer supports.
    pub max_zoom: u8,
}

/// A map THEME: which map the user is looking at - the cartography. Presets
/// are vendored `MapCSS` palettes (`widgets::map_themes`, see its header for
/// provenance and licences - the `OpenFreeMap` designs are CC by 4.0, credit
/// is shown through `MapTheme::credit` / the layer's attribution); `Custom`
/// uses `MapTileLayer::style_css` (the built-in palette when that is empty).
///
/// Every theme has a LIGHT and a DARK rendering, and which one shows is not
/// the theme's decision but the cascade's - the same
/// `@media (prefers-color-scheme: dark)` answer every other node follows. So
/// `Apple` is one theme, not a light and a dark one: a window that turns dark
/// re-decodes the visible tiles with the dark palette on its own. The two
/// halves are `MapTheme::stylesheet` under a light and a dark window theme.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MapTheme {
    /// The platform's familiar cartography: Apple-like on macOS / iOS,
    /// Google-like on Android, Positron elsewhere.
    #[default]
    System,
    /// CARTO Positron via `OpenFreeMap` (desaturated); CARTO Dark Matter in
    /// dark mode.
    Positron,
    /// OSM Bright via `OpenFreeMap` (colourful); Dark Matter in dark mode.
    Bright,
    /// OSM Liberty via `OpenFreeMap` (blue sea); Dark Matter in dark mode.
    Liberty,
    /// A Google-Maps-like look; Google Maps' published "Night mode" palette
    /// in dark mode.
    Google,
    /// An Apple-Maps-like look, light and dark.
    Apple,
    /// The caller's own `MapTileLayer::style_css`.
    Custom,
}

/// The LIGHT/DARK half of a map look — the axis the CASCADE owns.
///
/// This is deliberately not a `MapTheme` variant. Every cartography style has
/// both a light and a dark rendering, and which one to show is the same
/// question `@media (prefers-color-scheme: dark)` already answers for every
/// other node in the tree. The widget must not answer it a second time, with
/// its own platform rules, against its own copy of the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MapColorScheme {
    #[default]
    Light,
    Dark,
}

impl MapColorScheme {
    /// The scheme of the mode the window shows - what the render reads
    /// (`VirtualViewCallbackInfo::window_mode`, the mode the window's cascade
    /// resolves, the app's pin included), so the tiles and the stylesheet
    /// around them never disagree about what "dark" means.
    #[must_use]
    pub const fn from_window_theme(theme: DarkLightMode) -> Self {
        match theme {
            DarkLightMode::Dark => Self::Dark,
            DarkLightMode::Light => Self::Light,
        }
    }
}

/// One concrete `MapCSS` sheet: a [`MapTheme`] taken to a [`MapColorScheme`]
/// — THE join of the two axes, and the only thing a tile is ever decoded with
/// or keyed by. Not public API (`MapTheme` is): the widget's cache and worker
/// speak in looks, the app speaks in themes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MapLook {
    /// CARTO Positron (light).
    Positron,
    /// OSM Bright (light).
    Bright,
    /// OSM Liberty (light).
    Liberty,
    /// CARTO Dark Matter — the dark half of every `OpenFreeMap` theme.
    DarkMatter,
    /// Google-Maps-like, light.
    GoogleLight,
    /// Google Maps' published "Night mode" palette.
    GoogleNight,
    /// Apple-Maps-like, light.
    AppleLight,
    /// Apple-Maps-like, dark.
    AppleDark,
    /// The caller's own `MapTileLayer::style_css`, in either scheme.
    Custom,
}

impl MapTheme {
    /// The platform's familiar cartography. A FAMILY choice, not a light/dark
    /// one — picking Apple-like maps on Apple platforms is a product decision
    /// that has nothing to do with the colour scheme, which is why this `cfg!`
    /// is legitimate where a light/dark `cfg!` would not be.
    #[must_use]
    pub const fn platform_family() -> Self {
        if cfg!(any(target_os = "macos", target_os = "ios")) {
            Self::Apple
        } else if cfg!(target_os = "android") {
            Self::Google
        } else {
            Self::Positron
        }
    }

    /// This theme rendered for `scheme`: the only place a (theme, scheme) pair
    /// becomes one concrete sheet. Bright and Liberty are light-only designs;
    /// their dark half is Dark Matter, the same pairing `MapLibre`'s demo
    /// styles use.
    #[must_use]
    pub const fn look(self, scheme: MapColorScheme) -> MapLook {
        let dark = matches!(scheme, MapColorScheme::Dark);
        match self {
            Self::System => Self::platform_family().look(scheme),
            Self::Positron | Self::Bright | Self::Liberty if dark => MapLook::DarkMatter,
            Self::Positron => MapLook::Positron,
            Self::Bright => MapLook::Bright,
            Self::Liberty => MapLook::Liberty,
            Self::Google => {
                if dark {
                    MapLook::GoogleNight
                } else {
                    MapLook::GoogleLight
                }
            }
            Self::Apple => {
                if dark {
                    MapLook::AppleDark
                } else {
                    MapLook::AppleLight
                }
            }
            Self::Custom => MapLook::Custom,
        }
    }

    /// The MapCSS sheet this theme renders with under `window_theme`; empty for
    /// `Custom` (the layer's `style_css` is the sheet then).
    #[must_use]
    pub fn stylesheet(self, window_theme: DarkLightMode) -> AzString {
        AzString::from(
            self.look(MapColorScheme::from_window_theme(window_theme))
                .sheet(),
        )
    }

    /// Returns the map license attribution string required for `window_theme` (empty for custom or authored themes).
    #[must_use]
    pub fn credit(self, window_theme: DarkLightMode) -> AzString {
        AzString::from(
            self.look(MapColorScheme::from_window_theme(window_theme))
                .credit_str(),
        )
    }
}

impl MapLook {
    /// The `MapCSS` sheet; empty for `Custom`.
    #[must_use]
    pub fn stylesheet(self) -> AzString {
        AzString::from(self.sheet())
    }

    /// [`Self::stylesheet`] as the static slice (internal, no allocation).
    #[must_use]
    pub(crate) const fn sheet(self) -> &'static str {
        use super::map_themes as t;
        match self {
            Self::Positron => t::POSITRON,
            Self::Bright => t::BRIGHT,
            Self::Liberty => t::LIBERTY,
            Self::DarkMatter => t::DARK,
            Self::GoogleLight => t::GOOGLE_LIGHT,
            Self::GoogleNight => t::GOOGLE_NIGHT,
            Self::AppleLight => t::APPLE_LIGHT,
            Self::AppleDark => t::APPLE_DARK,
            Self::Custom => "",
        }
    }

    /// Is this the dark half?
    #[must_use]
    pub const fn is_dark(self) -> bool {
        matches!(self, Self::DarkMatter | Self::GoogleNight | Self::AppleDark)
    }

    /// The credit line a design's licence asks for (internal, no allocation).
    #[must_use]
    pub(crate) const fn credit_str(self) -> &'static str {
        match self {
            Self::Positron => "Style: Positron © CARTO (CC BY 4.0) via OpenFreeMap",
            Self::DarkMatter => "Style: Dark Matter © CARTO (CC BY 4.0) via OpenFreeMap",
            Self::Bright => "Style: OSM Bright © OpenMapTiles (CC BY 4.0) via OpenFreeMap",
            Self::Liberty => "Style: OSM Liberty (CC BY 4.0) via OpenFreeMap",
            Self::GoogleNight => "Style: Google Maps Platform night-mode sample (Apache-2.0)",
            Self::GoogleLight | Self::AppleLight | Self::AppleDark | Self::Custom => "",
        }
    }
}

impl MapTileLayer {
    /// Selects a `MapTheme` and appends its required light/dark license attributions to the layer credit.
    #[must_use]
    pub fn with_theme(mut self, theme: MapTheme) -> Self {
        self.theme = theme;
        for look in [
            theme.look(MapColorScheme::Light),
            theme.look(MapColorScheme::Dark),
        ] {
            let credit = look.credit_str();
            if !credit.is_empty() && !self.attribution.as_str().contains(credit) {
                let mut s = self.attribution.as_str().to_string();
                if !s.is_empty() {
                    s.push_str(" · ");
                }
                s.push_str(credit);
                self.attribution = AzString::from(s);
            }
        }
        self
    }

    /// The MapCSS the tiles are decoded with under `window_theme`: a non-empty
    /// `style_css` always wins; else the theme's sheet for that half; else the
    /// built-in palette (empty).
    #[must_use]
    pub fn effective_style_css(&self, window_theme: DarkLightMode) -> AzString {
        self.effective_style_css_for(
            self.theme
                .look(MapColorScheme::from_window_theme(window_theme)),
        )
    }

    /// [`Self::effective_style_css`] for one concrete look — what the cache
    /// and the worker deal in.
    #[must_use]
    pub(crate) fn effective_style_css_for(&self, look: MapLook) -> AzString {
        if !self.style_css.as_str().is_empty() {
            return self.style_css.clone();
        }
        AzString::from(look.sheet())
    }
}

/// The ground under a map's tiles as CSS: the land colour (`canvas`) of the
/// layer's light look, and of its dark look under `prefers-color-scheme:
/// dark`, so it switches with the window as every other node does. It shows
/// before the first tile arrives, under a tile still loading and beyond the
/// poles.
#[must_use]
pub fn map_ground_css(layer: &MapTileLayer) -> String {
    let ground = |scheme: MapColorScheme| {
        let sheet = layer.effective_style_css_for(layer.theme.look(scheme));
        let rgb = super::map_themes::canvas_fill(sheet.as_str())
            .or_else(|| super::map_themes::parse_hex_rgb(super::map_themes::DEFAULT_CANVAS))
            .unwrap_or([0xd6, 0xd8, 0xdb]);
        alloc::format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
    };
    alloc::format!(
        "background: {}; @media (prefers-color-scheme: dark) {{ background: {}; }}",
        ground(MapColorScheme::Light),
        ground(MapColorScheme::Dark)
    )
}

impl Default for MapTileLayer {
    fn default() -> Self {
        Self {
            // OpenFreeMap's public planet vector tiles (full-detail OSM, z0–14, no
            // API key). The tile path is VERSIONED by planet-build date — the
            // unversioned `/planet/{z}/{x}/{y}.pbf` returns empty tiles. The version
            // below is the current build from the TileJSON at
            // `https://tiles.openfreemap.org/planet` (`tiles[0]`); when OpenFreeMap
            // rebuilds the planet this goes stale, so the proper long-term path is to
            // resolve it on the background thread by fetching that TileJSON first (a
            // follow-up to the Leaflet-style layer work). Raster relief is also
            // available at `…/natural_earth/ne2sr/{z}/{x}/{y}.png` (z0–6).
            url_template: AzString::from(
                "https://tiles.openfreemap.org/planet/20260531_080002_pt/{z}/{x}/{y}.pbf",
            ),
            min_zoom: 0,
            max_zoom: 14,
            attribution: AzString::from(
                "© OpenFreeMap © OpenMapTiles · Data © OpenStreetMap contributors",
            ),
            style_css: AzString::from(""),
            theme: MapTheme::System,
        }
    }
}

/// Centre + zoom + camera state. The Leaflet shape
/// (`map.setView([lat, lon], zoom)`) plus the `MapLibre` camera: `bearing_deg`
/// rotates the map (clockwise, degrees), `pitch_deg` tilts it away from the
/// viewer (0 = straight down, up to `MAX_PITCH_DEG`). Both render as a
/// CSS `perspective() rotateX() rotate()` transform on the tile canvas -
/// `MapWidget::with_pitch` / `with_bearing`, right-drag, or a rotate
/// gesture drive them. Panning and tapping work in the un-tilted plane.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct MapViewport {
    /// Viewport center latitude in decimal degrees (`-90.0..=90.0`).
    pub centre_lat_deg: f64,
    /// Viewport center longitude in decimal degrees (`-180.0..=180.0`).
    pub centre_lon_deg: f64,
    /// Continuous slippy-map zoom level (`0.0` = whole world).
    pub zoom: f32,
    /// Clockwise map rotation bearing in degrees (`0.0` = north up).
    pub bearing_deg: f32,
    /// Camera tilt angle from nadir in degrees.
    pub pitch_deg: f32,
}

impl Default for MapViewport {
    fn default() -> Self {
        // A neutral "whole world, slightly zoomed in" default. Apps
        // care will replace this immediately.
        Self {
            centre_lat_deg: 0.0,
            centre_lon_deg: 0.0,
            zoom: 2.0,
            bearing_deg: 0.0,
            pitch_deg: 0.0,
        }
    }
}

/// A geographic coordinate in degrees. Returned by
/// `MapWidget::latlon_at_px` and (P3) the map's `on_pin_tap` hook.
#[derive(Debug, Clone, Copy, PartialEq)]
#[repr(C)]
pub struct MapLatLon {
    /// Geographic latitude in decimal degrees.
    pub lat_deg: f64,
    /// Geographic longitude in decimal degrees.
    pub lon_deg: f64,
}

// ────────── MapWidget builder ──────────────────────────────────────────

/// Interactive slippy map widget rendering vector map tiles onto a `VirtualView` canvas with pan and zoom support.
// NOTE: `MapWidget` mirrors the api.json struct field-for-field so the
// codegen FFI transmute stays sound. Callback fields (e.g.
// `on_viewport_changed`) ARE allowed: codegen keeps `AzMapWidget` in sync
// (the Button / Camera pattern). The Rust-only tile-fetch worker stays in
// the FFI-opaque `MapTileCache` dataset (installed when the map mounts).
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct MapWidget {
    /// Tile provider / layer source rendered by the map widget.
    pub layer: MapTileLayer,
    /// Initial camera center, zoom, bearing, and pitch.
    pub viewport: MapViewport,
    /// Optional custom CSS properties applied to the outer map container.
    pub container_style: OptionCssPropertyWithConditionsVec,
    /// Optional hook fired when the user pans / zooms (effects / persist
    /// the viewport). FFI-exposed; re-set on each fresh build.
    pub on_viewport_changed: OptionMapViewportChanged,
    /// Optional hook fired when the user taps the map, with the tapped
    /// lat/lon. FFI-exposed; re-set on each fresh build.
    pub on_pin_tap: OptionMapPinTap,
    /// Optional hook fired when the map is mounted, returning the `MapSetup`
    /// its tile fetches run on (a shared connection pool, a thread pool, an
    /// in-flight limit). FFI-exposed; re-set on each fresh build.
    pub on_mount: OptionMapMount,
    /// The lines, areas and markers drawn on the map, in order (see
    /// `MapOverlay`). The map's own view draws them, so a pan or a zoom
    /// moves them without a rebuild of the app's DOM.
    pub overlays: MapOverlayVec,
    /// Optional hook fired when the user taps a marker, with the marker's
    /// `id`. A tap on a marker drops no pin. FFI-exposed; re-set on each
    /// fresh build.
    pub on_marker_tap: OptionMapMarkerTap,
}

/// The runtime-installed tile fetcher every map picks up when it mounts.
/// Registered once at startup by the dll (the worker lives there, with the
/// MVT / Mercator dependencies).
static MAP_TILE_FETCHER: azul_core::sync::OnceLock<crate::thread::ThreadCallback> =
    azul_core::sync::OnceLock::new();

/// Install the framework-owned tile fetcher. The first registration wins;
/// returns `false` when one was already installed.
pub fn register_map_tile_fetcher(cb: crate::thread::ThreadCallback) -> bool {
    MAP_TILE_FETCHER.set(cb).is_ok()
}

/// Whether a tile fetcher has been installed (i.e. whether a mounted map
/// loads tiles or renders placeholders).
#[must_use]
pub fn has_map_tile_fetcher() -> bool {
    MAP_TILE_FETCHER.get().is_some()
}

impl MapWidget {
    /// Creates a `MapWidget` backed by tile `layer` at default viewport coordinates.
    ///
    /// # Arguments
    ///
    /// * `layer` - Layer parameter (`MapTileLayer`, passed as `MapTileLayer`).
    ///
    /// # Returns
    ///
    /// A newly constructed `MapWidget` instance ready for configuration or use.
    #[must_use]
    pub fn create(layer: MapTileLayer) -> Self {
        Self {
            layer,
            viewport: MapViewport::default(),
            container_style: OptionCssPropertyWithConditionsVec::None,
            on_viewport_changed: OptionMapViewportChanged::None,
            on_pin_tap: OptionMapPinTap::None,
            on_mount: OptionMapMount::None,
            overlays: MapOverlayVec::from_const_slice(&[]),
            on_marker_tap: OptionMapMarkerTap::None,
        }
    }

    /// Sets the initial `MapViewport` and returns the updated `MapWidget`.
    #[must_use]
    pub const fn with_viewport(mut self, viewport: MapViewport) -> Self {
        self.viewport = viewport;
        self
    }

    /// Pick a look for the tile layer (see `MapTheme`); `System` follows
    /// the window's light / dark theme.
    #[must_use]
    pub fn with_theme(mut self, theme: MapTheme) -> Self {
        self.layer = self.layer.with_theme(theme);
        self
    }

    /// Sets the map camera tilt in degrees (`0` is top-down, clamped to `MAX_PITCH_DEG`).
    #[must_use]
    pub fn with_pitch(mut self, pitch_deg: f32) -> Self {
        self.viewport.pitch_deg = clamp_pitch(pitch_deg);
        self
    }

    /// Rotate the map (clockwise degrees, normalised to `-180..180`).
    /// Right-drag horizontally or a rotate gesture changes it at runtime.
    #[must_use]
    pub const fn with_bearing(mut self, bearing_deg: f32) -> Self {
        self.viewport.bearing_deg = normalize_bearing(bearing_deg);
        self
    }

    /// Overrides CSS styling on the outer map container and returns `self`.
    #[must_use]
    pub fn with_container_style(mut self, css: CssPropertyWithConditionsVec) -> Self {
        self.container_style = OptionCssPropertyWithConditionsVec::Some(css);
        self
    }

    /// Set a hook fired when the user pans / zooms the map. The map owns its
    /// own pan/pinch state; this lets your app observe or persist the
    /// resulting `MapViewport`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapViewportChangedCallback` invoked by `MapWidget::set_on_viewport_changed` (`MapViewportChangedCallback` callback wrapper).
    pub fn set_on_viewport_changed<C: Into<MapViewportChangedCallback>>(
        &mut self,
        data: RefAny,
        callback: C,
    ) {
        self.on_viewport_changed = Some(MapViewportChanged {
            refany: data,
            callback: callback.into(),
        })
        .into();
    }

    /// Builder form of `set_on_viewport_changed`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapViewportChangedCallback` invoked by `MapWidget::with_on_viewport_changed` (`MapViewportChangedCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `MapWidget` with `on viewport changed` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_viewport_changed<C: Into<MapViewportChangedCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_viewport_changed(data, callback);
        self
    }

    /// Set a hook fired when the user taps the map (a press + release at ~the
    /// same point, no drag), with the tapped lat/lon.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapPinTapCallback` invoked by `MapWidget::set_on_pin_tap` (`MapPinTapCallback` callback wrapper).
    pub fn set_on_pin_tap<C: Into<MapPinTapCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_pin_tap = Some(MapPinTap {
            refany: data,
            callback: callback.into(),
        })
        .into();
    }

    /// Builder form of `set_on_pin_tap`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapPinTapCallback` invoked by `MapWidget::with_on_pin_tap` (`MapPinTapCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `MapWidget` with `on pin tap` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_pin_tap<C: Into<MapPinTapCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_pin_tap(data, callback);
        self
    }

    /// Draw `overlays` on the map (lines, areas, markers), replacing the
    /// ones set before.
    pub fn set_overlays(&mut self, overlays: MapOverlayVec) {
        self.overlays = overlays;
    }

    /// Builder form of `set_overlays`.
    #[must_use]
    pub fn with_overlays(mut self, overlays: MapOverlayVec) -> Self {
        self.set_overlays(overlays);
        self
    }

    /// Draw `overlay` on the map, over the ones added before.
    pub fn add_overlay(&mut self, overlay: MapOverlay) {
        let mut all = core::mem::replace(&mut self.overlays, MapOverlayVec::from_const_slice(&[]))
            .into_library_owned_vec();
        all.push(overlay);
        self.overlays = MapOverlayVec::from_vec(all);
    }

    /// Set a hook fired when the user taps a marker, with the marker's `id`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapMarkerTapCallback` invoked by `MapWidget::set_on_marker_tap` (`MapMarkerTapCallback` callback wrapper).
    pub fn set_on_marker_tap<C: Into<MapMarkerTapCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_marker_tap = Some(MapMarkerTap {
            refany: data,
            callback: callback.into(),
        })
        .into();
    }

    /// Builder form of `set_on_marker_tap`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapMarkerTapCallback` invoked by `MapWidget::with_on_marker_tap` (`MapMarkerTapCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `MapWidget` with `on marker tap` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_marker_tap<C: Into<MapMarkerTapCallback>>(
        mut self,
        data: RefAny,
        callback: C,
    ) -> Self {
        self.set_on_marker_tap(data, callback);
        self
    }

    /// Sets a callback invoked when the map mounts to customize its `MapSetup` (for example, to supply a shared `HttpClient` or `ThreadPool`).
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapMountCallback` invoked by `MapWidget::set_on_mount` (`MapMountCallback` callback wrapper).
    pub fn set_on_mount<C: Into<MapMountCallback>>(&mut self, data: RefAny, callback: C) {
        self.on_mount = Some(MapMount {
            refany: data,
            callback: callback.into(),
        })
        .into();
    }

    /// Builder form of `set_on_mount`.
    ///
    /// # Arguments
    ///
    /// * `data` - Caller-owned user state passed through to the callback via `RefAny` (for example `RefAny::new(MyState::default())`).
    /// * `callback` - Callback of type `MapMountCallback` invoked by `MapWidget::with_on_mount` (`MapMountCallback` callback wrapper).
    ///
    /// # Returns
    ///
    /// Updated `MapWidget` with `on mount` configured, allowing chained builder calls.
    #[must_use]
    pub fn with_on_mount<C: Into<MapMountCallback>>(mut self, data: RefAny, callback: C) -> Self {
        self.set_on_mount(data, callback);
        self
    }

    /// Projects container pixel `px` to geographic `(lat, lon)` under `viewport` using Web Mercator inverse math (inverse of `px_at_latlon`).
    #[must_use]
    pub fn latlon_at_px(
        viewport: MapViewport,
        px: azul_core::geom::LogicalPosition,
        container: azul_core::geom::LogicalSize,
    ) -> MapLatLon {
        let screen = (f64::from(px.x), f64::from(px.y));
        let grid = overlay::MapCamera::of(&viewport, container.width, container.height)
            .and_then(|camera| camera.unproject(screen))
            .unwrap_or(screen);
        let world = 256.0_f64 * 2.0_f64.powf(f64::from(viewport.zoom));
        let u = lon_to_tile_x(viewport.centre_lon_deg, 1.0)
            + (grid.0 - f64::from(container.width) * 0.5) / world;
        let v = lat_to_tile_y(viewport.centre_lat_deg, 1.0)
            + (grid.1 - f64::from(container.height) * 0.5) / world;
        let lon = tile_x_to_lon(u, 1.0);
        // Wrapped onto the world when it is a number; an infinity (a world of
        // no size) saturates, NaN stays NaN.
        let lon = if lon.is_finite() {
            wrap_lon(lon)
        } else {
            lon.clamp(-180.0, 180.0)
        };
        MapLatLon {
            lat_deg: tile_y_to_lat(v, 1.0).clamp(-85.0, 85.0),
            lon_deg: lon,
        }
    }

    /// Projects geographic `coord` to container pixel coordinates under `viewport` (inverse of `latlon_at_px`).
    #[allow(clippy::cast_possible_truncation)] // bounded layout/render numeric cast
    #[must_use]
    pub fn px_at_latlon(
        viewport: MapViewport,
        coord: MapLatLon,
        container: azul_core::geom::LogicalSize,
    ) -> azul_core::geom::LogicalPosition {
        let grid = grid_point(&viewport, coord, container.width, container.height);
        let (x, y) = overlay::MapCamera::of(&viewport, container.width, container.height)
            .and_then(|camera| camera.project(grid))
            .unwrap_or(grid);
        azul_core::geom::LogicalPosition::new(x as f32, y as f32)
    }

    /// Moves the mounted map at `node` to `viewport` in place, clamping zoom/tilt/bearing without rebuilding the parent DOM (`false` if invalid).
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `viewport` - Viewport parameter (`MapViewport`, passed as `MapViewport`).
    ///
    /// # Returns
    ///
    /// `true` if `update_camera` succeeded or matched, or `false` otherwise.
    pub fn update_camera(info: &mut CallbackInfo, node: azul_core::dom::DomNodeId, viewport: MapViewport) -> bool {
        let Some(mut data) = info.get_dataset(node) else {
            return false;
        };
        move_camera(&mut data, info, viewport)
    }

    /// Replaces lines, polygons, and markers on a mounted map at `node` in place without rebuilding the parent DOM (`false` if `node` is not a map root).
    ///
    /// # Arguments
    ///
    /// * `info` - Info parameter (`CallbackInfo`, `CallbackInfo` callback wrapper).
    /// * `node` - Node parameter (`DomNodeId`, passed as `DomNodeId`).
    /// * `overlays` - Overlays parameter (`MapOverlayVec`, passed as `MapOverlayVec`).
    ///
    /// # Returns
    ///
    /// `true` if `update_overlays` succeeded or matched, or `false` otherwise.
    pub fn update_overlays(info: &mut CallbackInfo, node: azul_core::dom::DomNodeId, overlays: MapOverlayVec) -> bool {
        let Some(mut data) = info.get_dataset(node) else {
            return false;
        };
        replace_overlays(&mut data, info, overlays)
    }

    /// Builds the interactive map DOM with a `VirtualView` tile grid, mouse pan and pinch-zoom handlers, and a retained `MapTileCache`.
    /// Configure shared `HttpClient` or `ThreadPool` resources in `set_on_mount`.
    ///
    /// # Returns
    ///
    /// Resulting `Dom` value from `MapWidget::dom`.
    #[must_use]
    pub fn dom(self) -> Dom {
        use azul_core::dom::{ComponentEventFilter, EventFilter, HoverEventFilter};

        // The view's marker: how a tile arrival or a pan finds THIS map's
        // VirtualView to re-render (and no other view in the window).
        let view_marker = super::capture_common::next_capture_marker("map-view");
        let mut cache = MapTileCache::new(self.layer.clone(), self.viewport);
        cache.on_mount = self.on_mount;
        cache.on_viewport_changed = self.on_viewport_changed;
        cache.on_pin_tap = self.on_pin_tap;
        cache.on_marker_tap = self.on_marker_tap;
        cache.set_overlays(self.overlays);
        cache.view_marker = view_marker.clone();
        let dataset = RefAny::new(cache);
        let virtual_view_data = dataset.clone();

        let root = Dom::create_div()
            // Fill the container (the Leaflet contract) via absolute inset:0 rather
            // than height:100%. A percentage height only resolves against a parent
            // with a DEFINITE height; the usual map container is a `flex-grow` item
            // whose height is not definite for percentage children, so height:100%
            // there resolves to INFINITY → the VirtualView gets infinite bounds and
            // positions every tile at y=∞ (off-screen → blank map). Absolute inset:0
            // instead sizes against the container's final, finite content box. The
            // container MUST be a positioned box (the demo's `position: relative`);
            // a non-empty `container_style` (via `with_container_style`) overrides.
            .with_css(
                alloc::format!(
                    "position: absolute; top: 0; left: 0; right: 0; bottom: 0; overflow: hidden; \
                     {}",
                    map_ground_css(&self.layer)
                )
                .as_str(),
            )
            // The widget as a whole; the tile grid inside it is the part a
            // screen reader describes (see map_widget_render).
            .with_accessibility_info(azul_core::a11y::AccessibilityInfo::named(
                "Map",
                azul_core::a11y::AccessibilityRole::Grouping,
            ))
            .with_dataset(OptionRefAny::Some(dataset.clone()))
            .with_merge_callback(azul_core::dom::DatasetMergeCallback::from_ptr(merge_map_tile_cache))
            // AfterMount fires once when the widget first appears (and
            // again after a DOM-structure change re-mounts it). It's the
            // earliest point with a `CallbackInfo`, so we kick the
            // initial tile fetches here — without it the first frame's
            // tiles would stay `Pending` until the user panned/tapped.
            .with_callback(
                EventFilter::Component(ComponentEventFilter::AfterMount),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_after_mount),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseDown),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_down),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseMove),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_move),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseUp),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseLeave),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchStart),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_down),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchMove),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_move),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchEnd),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchCancel),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_up),
            )
            // Native gesture events (UIPinchGestureRecognizer on iOS,
            // ScaleGestureDetector on Android, NSMagnificationGestureRecognizer
            // on macOS) — fire through the same map_on_pointer_move handler
            // which reads `info.get_pinch()` and applies the zoom delta.
            .with_callback(
                EventFilter::Hover(HoverEventFilter::PinchIn),
                dataset.clone(),
                crate::callbacks::Callback::from_ptr(map_on_pointer_move),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::PinchOut),
                dataset,
                crate::callbacks::Callback::from_ptr(map_on_pointer_move),
            )
            .with_child(
                Dom::create_virtual_view(
                    virtual_view_data,
                    azul_core::callbacks::VirtualViewCallback::create(map_widget_render),
                )
                // Fill the widget div with a PERCENTAGE box (not absolute). The
                // outer div above is absolutely sized, so its height IS definite —
                // height:100% here resolves against it (441px), giving the
                // VirtualView a finite box. (Absolute-against-absolute collapses to
                // 0 in the solver; percentage-against-a-definite-parent does not.)
                .with_css("width: 100%; height: 100%; overflow: hidden;")
                .with_marker(azul_css::OptionString::Some(view_marker)),
            );

        // A caller-supplied container style replaces the default fill above
        // (`with_css_props` replaces the inline style) — the caller then owns sizing.
        match self.container_style.into_option() {
            // No opinion: keep the default fill declared above.
            None => root,
            // A caller-supplied style REPLACES it (`with_css_props` replaces the
            // inline style), so an empty vec is a real answer here — it means
            // "no properties", and the caller takes over sizing.
            Some(css) => root.with_css_props(css),
        }
    }
}

// ────────── Tile cache (dataset RefAny payload) ───────────────────────

/// What a cached tile IS: these coordinates, styled for that look.
///
/// The look is part of the KEY, not a stamp the cache checks and invalidates
/// on. Two looks of one tile are two entries that coexist, so switching look
/// (a light/dark flip, an app changing cartography) RE-KEYS the lookup and the
/// other variant stays cached — instantly available if the user flips back, and
/// usable as a fallback while the new one styles.
///
/// The old cache keyed on `MapTileId` alone and kept a single `decoded_theme`
/// beside it. Any disagreement between the two threw decoded tiles away and
/// re-fetched them, so a look that was not yet settled on the first frame cost
/// a second network round-trip for every visible tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileStyleKey {
    pub tile: MapTileId,
    pub look: MapLook,
}

// Ordered by hand: the ordering only has to be total and stable so the
// `BTreeMap` iterates deterministically for the debug log and the e2e
// snapshots, and a fieldless enum's discriminant is exactly that.
impl PartialOrd for TileStyleKey {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for TileStyleKey {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.tile
            .cmp(&other.tile)
            .then_with(|| (self.look as u8).cmp(&(other.look as u8)))
    }
}

/// How long a tile's drawing takes to fade in over what stood in for it,
/// in seconds.
pub const TILE_FADE_SECS: f64 = 0.16;

/// One drawing a tile's box shows ([`MapTileCache::tile_stack`]): which
/// one, and where it lies relative to the box, in tiles of the box's zoom
/// (the box is `0..1` across). An ancestor `d` levels up is `2^d` across and
/// shifted onto the box's part of it; a child is half the box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TilePiece {
    pub key: TileStyleKey,
    pub left: f64,
    pub top: f64,
    pub size: f64,
    /// 0 (not yet visible) .. 1.
    pub opacity: f32,
}

impl TilePiece {
    /// `key`'s drawing over the whole box.
    #[must_use]
    pub const fn whole(key: TileStyleKey, opacity: f32) -> Self {
        Self {
            key,
            left: 0.0,
            top: 0.0,
            size: 1.0,
            opacity,
        }
    }
}

/// How far a fade of `secs` is after `elapsed` seconds, `0..=1`. The last
/// thousandth snaps to 1 so a fade measured at its end time is over, not a
/// rounding error short of it.
#[allow(clippy::cast_possible_truncation)] // a fraction in 0..=1
fn fade_progress(elapsed: f64, secs: f64) -> f32 {
    if secs <= 0.0 || elapsed.is_nan() {
        return 1.0;
    }
    let t = (elapsed / secs).clamp(0.0, 1.0);
    if t >= 0.999 {
        1.0
    } else {
        t as f32
    }
}

#[derive(Debug)]
pub struct MapTileCache {
    pub layer: MapTileLayer,
    pub viewport: MapViewport,
    /// `Ready(svg)` once the tile has been fetched + styled for THIS key's
    /// look; `Pending` while queued, `Fetching` while a worker thread is
    /// in flight; absent otherwise. `BTreeMap` for deterministic
    /// iteration so the debug log + e2e snapshots are stable.
    pub tiles: BTreeMap<TileStyleKey, TileEntry>,
    /// The tile's raw MVT payload, keyed by coordinates ALONE because the bytes
    /// do not depend on the look — the same features are styled differently.
    ///
    /// This is what makes a look change free of network traffic: a restyle is
    /// handed these bytes and performs no HTTP request at all. A tile is
    /// therefore fetched at most once per session no matter how often the
    /// cascade's light/dark answer changes.
    pub tile_bytes: BTreeMap<MapTileId, azul_css::U8Vec>,
    /// Worker thread entry point that fetches + decodes one tile.
    /// Installed on mount from [`register_map_tile_fetcher`] (the MVT
    /// decoder lives in `azul-dll`, which `azul-layout` can't depend
    /// on). `None` means "no fetch wired": tiles stay `Pending` and
    /// the placeholder grid renders. Lives on the persistent cache the
    /// merge callback keeps. Held as the `ThreadCallback` wrapper (not the
    /// raw fn pointer) so it round-trips through the FFI codegen.
    pub fetch_callback: Option<crate::thread::ThreadCallback>,
    /// Pixel coordinates of the cursor at the last mouse-down /
    /// touch-down on the widget. `Some` while a drag is in flight,
    /// `None` between drags. The framework consults this on every
    /// mouse-move to derive the pixel delta, which then converts to a
    /// lat/lon delta via the Web Mercator inverse.
    pub drag_anchor: Option<azul_core::geom::LogicalPosition>,
    /// The pinch in flight: its scale at its last update
    /// (`DetectedPinch::scale`, cumulative since the gesture began).
    /// `None` between gestures. Each update adds
    /// `dz = log2(scale / pinch_anchor)` to `viewport.zoom` - from 1.0 on
    /// the update that begins a gesture - and stores its scale here, so the
    /// gesture stays continuous across many frames and a new one starts
    /// where the last one left the map.
    pub pinch_anchor: Option<f32>,
    /// The user's `on_viewport_changed` hook, copied here from the builder
    /// so the pan / pinch callbacks can fire it. Carried across relayout.
    pub on_viewport_changed: OptionMapViewportChanged,
    /// Pixel position of the last pointer-down (the original press point, not
    /// overwritten by pan moves). Used to tell a tap from a drag in pointer-up.
    pub press_origin: Option<azul_core::geom::LogicalPosition>,
    /// Pixel position of the last right-button press while a camera drag
    /// (tilt / rotate) is in flight; `None` between drags.
    pub tilt_anchor: Option<azul_core::geom::LogicalPosition>,
    /// A MEMO of the look the last render resolved — nothing more.
    ///
    /// The render decides the look from the style available at render time and
    /// writes it here purely so the spawn/sweep callbacks (which have no render
    /// info) know which key to fill. It is deliberately NOT a validity stamp:
    /// changing it invalidates nothing and discards nothing, because the look
    /// is part of every tile's key.
    pub active_look: MapLook,
    /// The light/dark the window showed at the last render
    /// (`VirtualViewCallbackInfo::window_mode`): the look the tiles are keyed,
    /// fetched and drawn in. Only the render writes it - the window's mode is
    /// the one answer, and the engine renders the view again when it moves;
    /// the fetch sweep and the pointer handlers queue work in the look the
    /// render resolved. `None` before the first render.
    pub cascade_scheme: Option<MapColorScheme>,
    /// The user's `on_pin_tap` hook, copied from the builder so pointer-up can
    /// fire it. Carried across relayout.
    pub on_pin_tap: OptionMapPinTap,
    /// The user's `on_mount` hook, copied from the builder so mount can fire
    /// it. Carried across relayout.
    pub on_mount: OptionMapMount,
    /// What tile fetches run on, as the `on_mount` hook last returned it.
    ///
    /// Written on mount, never by a rebuild: the merge callback keeps the old
    /// cache, so a shared pool stays attached through every relayout and is
    /// released when the map leaves the tree and this cache drops.
    pub setup: MapSetup,
    /// What this map's tile workers have written to the disk cache folder,
    /// shared by every worker it starts ([`TileFetchInit::disk_usage`]).
    pub disk_usage: Arc<disk_cache::FolderUsage>,
    /// The tiles the view needs, as the last render or zoom gesture computed
    /// them. `None` until the first one. Queued tiles outside it are forgotten
    /// by the next spawn pass (see [`MapTileCache::drop_unwanted_pending`]).
    pub wanted: Option<WantedTiles>,
    /// What the render places for a `Ready` tile, under the same key: the
    /// image and the labels [`draw_tile_svg`] made of it on the worker.
    /// Kept in step with `tiles` by the cache's own methods, and bounded
    /// tighter than it ([`MAX_DRAWN_TILES`]): each holds a 1 MB image.
    pub drawn: BTreeMap<TileStyleKey, DrawnTile>,
    /// The marker on this map's `VirtualView` node, unique per build (the
    /// merge adopts the newest): a tile that arrives or a pan re-renders THIS
    /// map's view, not every view in the window.
    pub view_marker: AzString,
    /// The lines, areas and markers the render draws, as the newest build
    /// declared them (the merge adopts them). Changed only through
    /// [`MapTileCache::set_overlays`], which keeps `overlay_cache` in step.
    pub overlays: MapOverlayVec,
    /// The parts of the lines and areas the render cut into tiles, kept
    /// between renders so a pan cuts nothing.
    pub overlay_cache: OverlayCache,
    /// The user's `on_marker_tap` hook, copied from the builder so a
    /// marker's release can fire it. Carried across relayout.
    pub on_marker_tap: OptionMapMarkerTap,
    /// The marker under the press in flight, by id; `None` between presses
    /// and for a press on the open map. Its release is the marker's tap, and
    /// while it is set the map's own press, drag and tap leave the press alone.
    pub pressed_marker: Option<u64>,
    /// The view's size (width, height) at the last render, px: the camera a
    /// drag is unprojected through when the event reports no node size.
    pub view_size: (f32, f32),
    /// The labels the last renders showed, held or fading: what keeps a
    /// label in its slot from one frame to the next (see [`labels`]).
    pub labels: labels::LabelPlacement,
    /// When the last fade in flight ends ([`map_clock`] seconds): a label
    /// fading in or out, a tile fading in over its stand-in. Written by the
    /// render; the fade timer draws the view again until then.
    pub fade_until: f64,
    /// Whether the fade timer runs ([`keep_fading`] starts it, it stops
    /// itself once nothing has faded for a few ticks).
    pub fade_timer_running: bool,
    /// The fade timer's ticks in a row without a fade in flight.
    pub fade_idle_ticks: u32,
    /// When each drawing arrived ([`map_clock`] seconds), while it still
    /// fades in over what stood in for it ([`TILE_FADE_SECS`]); the render
    /// drops the entries whose fade is over. A drawing without an entry is
    /// shown at full.
    pub arrived: BTreeMap<TileStyleKey, f64>,
    /// The drawings the last render showed in place of a missing tile (an
    /// ancestor, children, the other look). The prune keeps them: without
    /// them the tile's box would be blank until its own drawing arrives.
    pub stand_ins: alloc::collections::BTreeSet<TileStyleKey>,
    /// The tiles the app shipped ([`MapSetup::seed_tiles`]), installed on
    /// mount: queued first at every look the map shows, never forgotten,
    /// never evicted (entry, drawing or bytes).
    pub pinned: alloc::collections::BTreeSet<MapTileId>,
    /// When each `Failed` entry failed ([`map_clock`] seconds): a wanted tile
    /// is queued again [`RETRY_FAILED_SECS`] later ([`Self::want_tiles_at`]).
    pub failed_at: BTreeMap<TileStyleKey, f64>,
    /// The map's debug log (`AZ_MAP_DEBUG`, `WidgetSettings::map_debug`). Set on mount from the
    /// window's settings: the render callback has no window to ask, and finds it here.
    pub debug: bool,
    /// The map prints its counters on stdout (`AZ_MAP_STATS`, `WidgetSettings::map_stats`). Set
    /// on mount like [`Self::debug`].
    pub stats: bool,
}

/// How long a tile whose fetch failed waits before the view asks for it
/// again, in seconds.
pub const RETRY_FAILED_SECS: f64 = 15.0;

impl MapTileCache {
    #[must_use]
    pub fn new(layer: MapTileLayer, viewport: MapViewport) -> Self {
        let active_look = layer.theme.look(MapColorScheme::Light);
        Self {
            layer,
            viewport,
            tiles: BTreeMap::new(),
            tile_bytes: BTreeMap::new(),
            fetch_callback: None,
            drag_anchor: None,
            pinch_anchor: None,
            press_origin: None,
            tilt_anchor: None,
            active_look,
            cascade_scheme: None,
            on_viewport_changed: OptionMapViewportChanged::None,
            on_pin_tap: OptionMapPinTap::None,
            on_mount: OptionMapMount::None,
            setup: MapSetup::new(),
            disk_usage: Arc::new(disk_cache::FolderUsage::default()),
            wanted: None,
            drawn: BTreeMap::new(),
            view_marker: AzString::from_const_str(""),
            overlays: MapOverlayVec::from_const_slice(&[]),
            overlay_cache: OverlayCache::new(),
            on_marker_tap: OptionMapMarkerTap::None,
            pressed_marker: None,
            view_size: (0.0, 0.0),
            labels: labels::LabelPlacement::new(),
            fade_until: 0.0,
            fade_timer_running: false,
            fade_idle_ticks: 0,
            arrived: BTreeMap::new(),
            stand_ins: alloc::collections::BTreeSet::new(),
            pinned: alloc::collections::BTreeSet::new(),
            failed_at: BTreeMap::new(),
            debug: false,
            stats: false,
        }
    }

    /// Takes the setup's seed tiles as tiles the map already has: their
    /// bytes go where a download's would, so drawing one is a restyle, and
    /// they are pinned.
    pub fn install_seed_tiles(&mut self) {
        for seed in self.setup.seed_tiles.as_ref() {
            if seed.bytes.as_ref().is_empty() {
                continue;
            }
            self.tile_bytes.insert(seed.tile, seed.bytes.clone());
            self.pinned.insert(seed.tile);
        }
    }

    /// Draw `overlays` from the next render on.
    pub fn set_overlays(&mut self, overlays: MapOverlayVec) {
        self.overlay_cache.adopt(overlays.as_slice());
        self.overlays = overlays;
    }

    /// File `drawn` - what the worker made of the tile - under `key`. The SVG
    /// it was drawn from is not kept: the drawing is all the render needs,
    /// and the tile's bytes (`tile_bytes`) redraw it, on the worker, should
    /// it be evicted.
    pub fn mark_tile_drawn(&mut self, key: TileStyleKey, drawn: DrawnTile) {
        self.tiles.insert(
            key,
            TileEntry::Ready {
                svg: AzString::from_const_str(""),
            },
        );
        // Only a first arrival fades in: a drawing that replaces one of the
        // same key (a revalidated tile that changed) takes its place at once.
        if self.drawn.insert(key, drawn).is_none() {
            self.arrived.insert(key, map_clock());
        }
        self.failed_at.remove(&key);
    }

    /// What `tile`'s box shows at `look` and clock time `now`, bottom first.
    ///
    /// A drawing of its own at full opacity is all there is. Otherwise the
    /// box shows what stands in for it - the other look's drawing of the same
    /// tile (a light/dark switch), else the nearest drawn ancestor scaled up
    /// (the world tile at the latest) with the drawn children over it (a zoom
    /// out) - and its own drawing, when it has one, fading in on top.
    #[must_use]
    pub fn tile_stack(&self, tile: MapTileId, look: MapLook, now: f64) -> Vec<TilePiece> {
        let own_key = TileStyleKey { tile, look };
        let own = self
            .drawn
            .contains_key(&own_key)
            .then(|| self.arrival_opacity(own_key, now));
        if own == Some(1.0) {
            return alloc::vec![TilePiece::whole(own_key, 1.0)];
        }
        let mut out = Vec::new();
        if let Some((key, _)) = looks_of(&self.drawn, tile).find(|(k, _)| k.look != look) {
            out.push(TilePiece::whole(*key, 1.0));
        } else {
            for d in 1..=tile.z.min(31) {
                let ancestor = MapTileId {
                    z: tile.z - d,
                    x: tile.x >> d,
                    y: tile.y >> d,
                };
                if let Some((found, _)) = self.best_drawn(ancestor, look) {
                    let mask = (1u32 << d) - 1;
                    out.push(TilePiece {
                        key: TileStyleKey {
                            tile: ancestor,
                            look: found,
                        },
                        left: -f64::from(tile.x & mask),
                        top: -f64::from(tile.y & mask),
                        size: f64::from(1u32 << d),
                        opacity: 1.0,
                    });
                    break;
                }
            }
            if tile.z < 31 {
                for j in 0..2u32 {
                    for i in 0..2u32 {
                        let child = MapTileId {
                            z: tile.z + 1,
                            x: tile.x * 2 + i,
                            y: tile.y * 2 + j,
                        };
                        if let Some((found, _)) = self.best_drawn(child, look) {
                            out.push(TilePiece {
                                key: TileStyleKey {
                                    tile: child,
                                    look: found,
                                },
                                left: f64::from(i) * 0.5,
                                top: f64::from(j) * 0.5,
                                size: 0.5,
                                opacity: 1.0,
                            });
                        }
                    }
                }
            }
        }
        if let Some(opacity) = own {
            out.push(TilePiece::whole(own_key, opacity));
        }
        out
    }

    /// How far `key`'s drawing has faded in at `now`: 1 when it arrived
    /// longer ago than [`TILE_FADE_SECS`] (or before anyone kept count).
    #[must_use]
    pub fn arrival_opacity(&self, key: TileStyleKey, now: f64) -> f32 {
        self.arrived
            .get(&key)
            .map_or(1.0, |at| fade_progress(now - at, TILE_FADE_SECS))
    }

    /// Queue `wanted`'s tiles for `look` and remember the range as what the
    /// view needs now.
    pub fn want_tiles(&mut self, wanted: WantedTiles, look: MapLook) {
        self.want_tiles_at(wanted, look, map_clock());
    }

    /// [`Self::want_tiles`] at clock time `now`. A wanted tile whose fetch
    /// failed at least [`RETRY_FAILED_SECS`] ago is queued again: the
    /// network may be back (a first start offline), and a failure that young
    /// is not retried, so a dead server is not asked on every render.
    pub fn want_tiles_at(&mut self, wanted: WantedTiles, look: MapLook, now: f64) {
        for tile in wanted.tiles() {
            let key = TileStyleKey { tile, look };
            let entry = self.tiles.entry(key).or_insert(TileEntry::Pending);
            if matches!(entry, TileEntry::Failed { .. })
                && self
                    .failed_at
                    .get(&key)
                    .is_none_or(|at| now - at >= RETRY_FAILED_SECS)
            {
                *entry = TileEntry::Pending;
                self.failed_at.remove(&key);
            }
        }
        self.wanted = Some(wanted);
    }

    /// Forget queued tiles the view no longer needs.
    ///
    /// A `Pending` tile is only a request: no worker is running for it, so
    /// dropping it costs nothing. Kept, it would be downloaded after the user has
    /// already panned or zoomed past it — every tile that was ever on screen
    /// would be. Tiles already `Fetching` are left alone; their worker is running
    /// and writes back into this entry.
    pub fn drop_unwanted_pending(&mut self) {
        let Some(wanted) = self.wanted else {
            return;
        };
        let pinned = &self.pinned;
        self.tiles.retain(|key, entry| {
            !matches!(entry, TileEntry::Pending)
                || wanted.contains(key.tile)
                || pinned.contains(&key.tile)
        });
    }

    /// The look to render right now: the layer's choice of cartography, taken
    /// to the cascade's light/dark. An explicitly pinned preset wins.
    #[must_use]
    pub const fn current_look(&self) -> MapLook {
        match self.cascade_scheme {
            Some(scheme) => self.layer.theme.look(scheme),
            // Not rendered yet: the light half. The first render resolves the
            // window's mode before it reads a key.
            None => self.layer.theme.look(MapColorScheme::Light),
        }
    }

    /// Record the look the renderer resolved. Returns `true` when it moved.
    ///
    /// This USED to be `adopt_theme`, and it used to push every decoded tile
    /// back to `Pending` so the worker would re-fetch and re-decode it. That
    /// was the conflation: a look is not a reason to throw away geometry. The
    /// look now selects a key, so a change here costs nothing — the tiles for
    /// the new look are styled from bytes already in `tile_bytes`, and the
    /// tiles for the old look stay cached.
    pub fn set_active_look(&mut self, look: MapLook) -> bool {
        let changed = self.active_look != look;
        self.active_look = look;
        changed
    }

    /// The key `tile` occupies at the look the cache is currently showing.
    #[must_use]
    pub const fn key_at_current_look(&self, tile: MapTileId) -> TileStyleKey {
        TileStyleKey {
            tile,
            look: self.current_look(),
        }
    }

    /// Insert / replace `tile`'s entry at the current look (a drawing filed
    /// for the old entry goes with it).
    pub fn insert_tile(&mut self, tile: MapTileId, entry: TileEntry) {
        let k = self.key_at_current_look(tile);
        self.tiles.insert(k, entry);
        self.drawn.remove(&k);
    }

    /// `tile`'s entry at the current look, if the cache holds one.
    #[must_use]
    pub fn tile_entry(&self, tile: MapTileId) -> Option<&TileEntry> {
        self.tiles.get(&self.key_at_current_look(tile))
    }

    /// Worker-thread → main-thread write path for a fetcher that hands back
    /// only the SVG: set the decoded SVG for a tile AT THE LOOK IT WAS STYLED
    /// FOR. Stamps `Ready`; the render draws it once ([`Self::drawing_for`]).
    /// The built-in worker draws the tile itself ([`Self::mark_tile_drawn`]).
    pub fn mark_tile_ready(&mut self, key: TileStyleKey, svg: AzString) {
        self.tiles.insert(key, TileEntry::Ready { svg });
        self.drawn.remove(&key);
        self.arrived.insert(key, map_clock());
        self.failed_at.remove(&key);
    }

    /// Mark a tile's fetch as failed so the grid doesn't re-spawn it
    /// every frame.
    pub fn mark_tile_failed(&mut self, key: TileStyleKey, error: AzString) {
        self.tiles.insert(key, TileEntry::Failed { error });
        self.drawn.remove(&key);
        self.failed_at.insert(key, map_clock());
    }

    /// The drawing to show for `tile`, preferring `want`: an exact hit, else
    /// another look's drawing of the same tile - the stand-in while a look
    /// change redraws it, as [`Self::best_available_svg`] is for SVGs.
    #[must_use]
    pub fn best_drawn(&self, tile: MapTileId, want: MapLook) -> Option<(MapLook, &DrawnTile)> {
        if let Some(drawn) = self.drawn.get(&TileStyleKey { tile, look: want }) {
            return Some((want, drawn));
        }
        looks_of(&self.drawn, tile)
            .next()
            .map(|(k, drawn)| (k.look, drawn))
    }

    /// The drawing the render places for `tile`, preferring `want`
    /// ([`Self::best_drawn`]). A `Ready` entry without a drawing - its
    /// fetcher handed back only the SVG ([`Self::mark_tile_ready`]) - is
    /// drawn here, on the calling (UI) thread, but ONCE: the drawing is kept
    /// like any other. The built-in worker never leaves one undrawn.
    pub fn drawing_for(&mut self, tile: MapTileId, want: MapLook) -> Option<DrawnTile> {
        if let Some((_, drawn)) = self.best_drawn(tile, want) {
            return Some(drawn.clone());
        }
        let exact = TileStyleKey { tile, look: want };
        let key = if matches!(self.tiles.get(&exact), Some(TileEntry::Ready { .. })) {
            exact
        } else {
            looks_of(&self.tiles, tile)
                .find(|(_, entry)| matches!(entry, TileEntry::Ready { .. }))
                .map(|(k, _)| *k)?
        };
        let drawn = match self.tiles.get(&key) {
            Some(TileEntry::Ready { svg }) => draw_tile_svg(svg.as_str()),
            _ => return None,
        };
        self.drawn.insert(key, drawn.clone());
        Some(drawn)
    }

    /// The best SVG the cache can show for `tile` right now, preferring
    /// `want` — the depth in "fix the fallback in depth".
    ///
    /// An exact hit is used as-is. Otherwise ANY other look of the same tile is
    /// returned: real cartography in the wrong palette beats a grey placeholder,
    /// and it is already in memory. This is what removes the flash of empty grid
    /// when the colour scheme flips — the previous look keeps painting until the
    /// restyle lands, and the restyle needs no network.
    #[must_use]
    pub fn best_available_svg(
        &self,
        tile: MapTileId,
        want: MapLook,
    ) -> Option<(MapLook, AzString)> {
        if let Some(TileEntry::Ready { svg }) = self.tiles.get(&TileStyleKey { tile, look: want }) {
            return Some((want, svg.clone()));
        }
        self.tiles.iter().find_map(|(k, e)| match e {
            TileEntry::Ready { svg } if k.tile == tile => Some((k.look, svg.clone())),
            _ => None,
        })
    }

    /// Bound the tile cache by evicting tiles far from the current viewport.
    ///
    /// Without this, `tiles` grows without limit - panning across the world or
    /// zooming in and out keeps every tile ever fetched (each decoded SVG is
    /// tens-to-hundreds of KB), so a long session leaks memory. Called after a
    /// viewport change once the new view's tiles are queued.
    ///
    /// Eviction is viewport-distance based (the right policy for spatial data,
    /// stronger than plain LRU): each tile is scored by zoom mismatch + squared
    /// distance from the viewport centre (projected into the current zoom's tile
    /// space), and the farthest are dropped first. IN-FLIGHT tiles
    /// (`Pending`/`Fetching`) are never evicted (their worker would write into a
    /// gone entry), and on-screen tiles score near-zero so they survive.
    ///
    /// The drawings (1 MB images) are bounded tighter, see
    /// [`MAX_DRAWN_TILES`].
    pub fn prune_distant_tiles(&mut self) {
        self.prune_styled_tiles();
        self.prune_drawn_tiles();
    }

    /// [`Self::prune_distant_tiles`] for the styled entries and their bytes.
    fn prune_styled_tiles(&mut self) {
        const MAX_CACHED_TILES: usize = 192;
        if self.tiles.len() <= MAX_CACHED_TILES {
            return;
        }

        // Higher score = farther from what the user sees = evict sooner (see
        // OTHER_LOOK_PENALTY).
        let active = self.active_look;
        let score = |k: &TileStyleKey| {
            tile_viewport_score(&self.viewport, &self.layer, k.tile)
                + if k.look == active {
                    0.0
                } else {
                    OTHER_LOOK_PENALTY
                }
        };

        // A stand-in's entry goes with its drawing (see prune_drawn_tiles).
        let (stand_ins, pinned) = (&self.stand_ins, &self.pinned);
        let mut evictable: Vec<(f64, TileStyleKey)> = self
            .tiles
            .iter()
            .filter(|(k, e)| {
                !matches!(e, TileEntry::Pending | TileEntry::Fetching)
                    && !stand_ins.contains(k)
                    && !pinned.contains(&k.tile)
            })
            .map(|(k, _)| (score(k), *k))
            .collect();
        // Farthest first.
        evictable.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(core::cmp::Ordering::Equal));

        let mut to_remove = self.tiles.len().saturating_sub(MAX_CACHED_TILES);
        for (_, k) in evictable {
            if to_remove == 0 {
                break;
            }
            self.tiles.remove(&k);
            to_remove -= 1;
        }

        // The byte cache is bounded by the same policy, but SEPARATELY: it is
        // keyed by coordinates, so one entry backs every look of a tile. Keep
        // bytes for any tile that still has a styled entry (a restyle must not
        // have to re-fetch), and drop the rest farthest-first.
        let live: alloc::collections::BTreeSet<MapTileId> =
            self.tiles.keys().map(|k| k.tile).collect();
        if self.tile_bytes.len() > MAX_CACHED_TILES {
            let mut byte_evictable: Vec<(f64, MapTileId)> = self
                .tile_bytes
                .keys()
                .filter(|t| !live.contains(t) && !self.pinned.contains(t))
                .map(|t| (tile_viewport_score(&self.viewport, &self.layer, *t), *t))
                .collect();
            byte_evictable
                .sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(core::cmp::Ordering::Equal));
            let mut drop_n = self.tile_bytes.len().saturating_sub(MAX_CACHED_TILES);
            for (_, t) in byte_evictable {
                if drop_n == 0 {
                    break;
                }
                self.tile_bytes.remove(&t);
                drop_n -= 1;
            }
        }
    }

    /// [`Self::prune_distant_tiles`] for the drawings: at most
    /// [`MAX_DRAWN_TILES`], the farthest (another look's first) dropped,
    /// never one of the tiles the view wants at the look it shows.
    ///
    /// A drawing takes its `Ready` entry with it: the entry keeps no SVG to
    /// draw again from ([`Self::mark_tile_drawn`]). Should the view want the
    /// tile again, the render queues it and the spawn pass redraws it on the
    /// worker - from its cached bytes, without a download.
    fn prune_drawn_tiles(&mut self) {
        // A drawing whose entry is gone or no longer `Ready` belongs to
        // nothing (the styled prune above, or an entry replaced since).
        let tiles = &self.tiles;
        self.drawn
            .retain(|k, _| matches!(tiles.get(k), Some(TileEntry::Ready { .. })));
        if self.drawn.len() <= MAX_DRAWN_TILES {
            return;
        }
        let active = self.active_look;
        let wanted = self.wanted;
        let (viewport, layer, stand_ins, pinned) =
            (&self.viewport, &self.layer, &self.stand_ins, &self.pinned);
        let mut evictable: Vec<(f64, TileStyleKey)> = self
            .drawn
            .keys()
            .filter(|k| !(k.look == active && wanted.is_some_and(|w| w.contains(k.tile))))
            .filter(|k| !stand_ins.contains(k) && !pinned.contains(&k.tile))
            .map(|k| {
                let penalty = if k.look == active {
                    0.0
                } else {
                    OTHER_LOOK_PENALTY
                };
                (tile_viewport_score(viewport, layer, k.tile) + penalty, *k)
            })
            .collect();
        // Farthest first.
        evictable.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(core::cmp::Ordering::Equal));
        let excess = self.drawn.len() - MAX_DRAWN_TILES;
        for (_, k) in evictable.into_iter().take(excess) {
            self.drawn.remove(&k);
            self.tiles.remove(&k);
            self.arrived.remove(&k);
        }
    }

    /// Every `Pending` tile, NEAREST TO THE VIEWPORT CENTRE FIRST — the
    /// order fetches are spawned in (`spawn_pending_tile_fetches` takes the
    /// head of this list each sweep).
    ///
    /// The sweep used to walk the `BTreeMap` in key order, `(z, x, y)`
    /// ascending: the first column spawned was the INVISIBLE west margin,
    /// and a lower-zoom leftover was fetched before anything at the current
    /// zoom — tiles visibly loaded from the left edge inwards. Ordering by
    /// [`tile_viewport_score`] puts the tile under the user's eyes first and
    /// the margin and stale zooms last, with nothing cancelled or lost.
    #[must_use]
    pub fn pending_tiles_nearest_first(&self) -> Vec<TileStyleKey> {
        let mut pending: Vec<(f64, TileStyleKey)> = self
            .tiles
            .iter()
            .filter(|(_, e)| matches!(e, TileEntry::Pending))
            .map(|(k, _)| (tile_viewport_score(&self.viewport, &self.layer, k.tile), *k))
            .collect();
        // Nearest first; the `(z, x, y)` key order breaks exact ties so the
        // result is deterministic.
        pending.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(core::cmp::Ordering::Equal)
                .then_with(|| a.1.cmp(&b.1))
        });
        pending.into_iter().map(|(_, k)| k).collect()
    }
}

/// What an entry for a look the map is NOT showing adds to its distance in
/// the eviction order: it goes first. It is a stand-in for a light / dark
/// flip that has already happened, not what the user looks at. Without it
/// a cache budget would be a budget on (tile, look) PAIRS, so while two
/// looks are live the number of distinct tiles it holds would silently
/// halve.
const OTHER_LOOK_PENALTY: f64 = 1.0e9;

/// The look whose keys sort first among a tile's (`TileStyleKey` orders a
/// tile's looks by discriminant): where [`looks_of`] starts.
const FIRST_LOOK: MapLook = MapLook::Positron;
const _: () = assert!(
    FIRST_LOOK as u8 == 0,
    "FIRST_LOOK must be MapLook's first variant"
);

/// Every entry of `map` for `tile`, at any look. A tile's keys are adjacent
/// in a map ordered by [`TileStyleKey`] (tile first), so this is a range,
/// not a scan of the whole cache.
fn looks_of<V>(
    map: &BTreeMap<TileStyleKey, V>,
    tile: MapTileId,
) -> impl Iterator<Item = (&TileStyleKey, &V)> + '_ {
    map.range(
        TileStyleKey {
            tile,
            look: FIRST_LOOK,
        }..,
    )
    .take_while(move |(k, _)| k.tile == tile)
}

/// How far a tile is from what the viewport shows (lower = nearer).
///
/// Zoom mismatch first (10 000 per level), then the squared distance of the
/// tile's centre from the viewport centre, both measured in the CURRENT
/// zoom's tile space so tiles of different zooms compare. One function for
/// both the fetch order (nearest first) and the cache eviction (farthest
/// first), so the two can never disagree about what "near the user" means.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded layout/render numeric
                                                                   // cast
fn tile_viewport_score(viewport: &MapViewport, layer: &MapTileLayer, id: MapTileId) -> f64 {
    let z = (viewport.zoom.floor() as i32)
        .clamp(i32::from(layer.min_zoom), i32::from(layer.max_zoom)) as u8;
    let tile_count = 1u32 << u32::from(z);
    let cx = lon_to_tile_x(viewport.centre_lon_deg, f64::from(tile_count));
    let cy = lat_to_tile_y(viewport.centre_lat_deg, f64::from(tile_count));
    let zt_count = 1u32 << u32::from(id.z);
    // Project the tile's centre into the CURRENT zoom's tile space so
    // distances across zoom levels are comparable.
    let scale = f64::from(tile_count) / f64::from(zt_count);
    let tx = (f64::from(id.x) + 0.5) * scale;
    let ty = (f64::from(id.y) + 0.5) * scale;
    let dz = f64::from((i32::from(id.z) - i32::from(z)).abs());
    let dx = tx - cx;
    let dy = ty - cy;
    dz * 10_000.0 + dx * dx + dy * dy
}

#[derive(Debug, Clone)]
pub enum TileEntry {
    /// Needed by the viewport, fetch not yet spawned.
    Pending,
    /// A worker thread is fetching / decoding this tile right now.
    /// Distinct from `Pending` so the spawn pass doesn't double-fire.
    Fetching,
    /// Tile decoded and styled. The built-in worker DRAWS it as well: the
    /// drawing is in `MapTileCache::drawn` under the same key and `svg` is
    /// empty. A fetcher that hands back only the SVG leaves it here; the
    /// render draws it once ([`MapTileCache::drawing_for`]).
    Ready { svg: AzString },
    /// Fetch failed. Held so the framework doesn't immediately
    /// re-try the same URL - caller can choose to clear failed
    /// entries on retry.
    Failed { error: AzString },
}

/// Worker-thread input: which tile to fetch, the resolved URL, and the
/// `MapCSS` stylesheet to apply when converting features to SVG. Boxed
/// into the `Thread::create` init `RefAny`.
#[derive(Debug, Clone)]
pub struct TileFetchInit {
    pub tile: MapTileId,
    pub url: AzString,
    /// The `MapCSS` to decode with: `MapTileLayer::effective_style_css` for
    /// the look being styled (empty = the built-in palette).
    pub style_css: AzString,
    /// The look `style_css` belongs to — echoed back in `TileReadyMsg` so the
    /// result is filed under the key it was actually styled for.
    pub look: MapLook,
    /// The tile's MVT payload when the cache already holds it.
    ///
    /// Non-empty turns this job into a pure RESTYLE: the worker decodes and
    /// styles these bytes and issues NO network request. This is what makes a
    /// colour-scheme flip cost zero fetches — the geometry is already here, only
    /// the palette changed.
    pub bytes: azul_css::U8Vec,
    /// The connection pool to download through, from the map's [`MapSetup`].
    /// `None` opens a connection for this tile alone.
    pub client: OptionHttpClient,
    /// The folder the tile is kept in on disk and looked up in first
    /// ([`MapSetup::disk_cache_dir`]); empty: no disk cache.
    pub cache_dir: AzString,
    /// That folder's cap ([`MapSetup::disk_cache_max_bytes`]).
    pub cache_max_bytes: u64,
    /// The ledger of what the map's workers have written to that folder:
    /// every job of one map carries the same one ([`MapTileCache::disk_usage`]),
    /// so the workers book into one count and the folder stays under its cap.
    pub disk_usage: Arc<disk_cache::FolderUsage>,
    /// The language the labels are in where a feature names itself in it
    /// (BCP 47, `de-DE`): the window's active language when the job was
    /// queued. A tile decoded earlier keeps its labels until it is decoded
    /// again.
    pub language: AzString,
    /// The worker's debug log (`AZ_MAP_DEBUG`, `WidgetSettings::map_debug` of the window the map
    /// is mounted in): the worker has no window to ask.
    pub debug: bool,
    /// The worker prints its per-tile numbers on stdout (`AZ_MAP_STATS`,
    /// `WidgetSettings::map_stats`), like [`Self::debug`].
    pub stats: bool,
}

/// Worker-thread output, sent back via `ThreadWriteBackMsg`. The
/// `map_tile_writeback` callback downcasts to this and stamps the
/// cache.
#[derive(Debug, Clone)]
pub struct TileReadyMsg {
    pub tile: MapTileId,
    /// Decoded SVG document for the tile, or empty on failure (with
    /// `error` set).
    pub svg: AzString,
    /// Empty on success; an error message on failure.
    pub error: AzString,
    /// The look the SVG was decoded for (from `TileFetchInit::look`).
    pub look: MapLook,
    /// The MVT payload the worker downloaded, handed back so the main thread
    /// can cache it and never fetch this tile again. Empty when the worker was
    /// given bytes to begin with (a restyle) — there is nothing new to store.
    pub bytes: azul_css::U8Vec,
    /// The tile drawn on the worker ([`draw_tile_svg`]): what the render
    /// places. `None` from a fetcher that hands back only `svg` - the render
    /// then draws that SVG itself, once.
    pub drawn: Option<DrawnTile>,
}

// ────────── Merge callback — cache survives relayout ─────────────────

/// Copy every entry from the previous frame's cache into the new
/// frame's cache. The next layout pass thus sees the same in-flight /
/// decoded set without re-fetching anything.
extern "C" fn merge_map_tile_cache(mut new_data: RefAny, mut old_data: RefAny) -> RefAny {
    // SHARE the previous cache across the relayout — do NOT copy its tiles into
    // the freshly-built one. The tile-fetch worker threads each hold a clone of
    // THIS very `RefAny` (handed to them at spawn time); returning it keeps their
    // writebacks landing in the same cache the VirtualView reads. The reconcile
    // pass re-points the VirtualView node's `refany` at this returned dataset
    // (core::diff::transfer_states), so the pure content callback reads it too.
    //
    // The old behaviour returned a fresh `new_data` with the old tiles *copied*
    // in. That orphaned the workers' clone after the first relayout: every tile
    // arriving later was written into the old, no-longer-rendered cache, so the
    // map stayed blank. Returning the persistent (old) cache fixes it at the root
    // — workers, dataset and VirtualView all reference one underlying allocation.
    //
    // The freshly-built `new_data` carries the layout-callback-controlled
    // CONFIG: the hooks and — critically — the viewport/layer the app passed
    // to `with_viewport()` / `create()` for THIS build. Adopt those into the persistent cache: app callbacks (zoom
    // buttons, Recentre, Locate) mutate app state and return RefreshDom, and
    // the merge previously discarded that new viewport ("viewport intact"),
    // so external viewport changes never took effect — only the widget's
    // internal drag/wheel (which mutate the persistent cache directly)
    // worked. Widget-internal changes stay consistent because every build's
    // `with_viewport()` receives the app state, which the on_viewport_changed
    // hook keeps in sync with internal pans/zooms.
    {
        let new_g = new_data.downcast_mut::<MapTileCache>();
        let old_guard = old_data.downcast_mut::<MapTileCache>();
        if let (Some(mut new_g), Some(mut old_g)) = (new_g, old_guard) {
            old_g.viewport = new_g.viewport;
            // Adopt the app's layer verbatim. There is nothing to invalidate: if
            // the app switched cartography, the next render simply looks up a
            // different key, and the tiles for the previous look stay cached (so
            // switching back is instant, and they serve as the fallback until
            // the new look styles). This block used to force `decoded_theme` to
            // a sentinel so `adopt_theme` would push every decoded tile back to
            // `Pending` — a rebuild that re-declared the SAME layer therefore
            // threw away and re-fetched the whole viewport.
            old_g.layer = new_g.layer.clone();
            old_g.on_viewport_changed = new_g.on_viewport_changed.clone();
            // The hook is adopted like the others, but `setup` and the fetch
            // worker are NOT: those were installed on mount and belong to the
            // widget instance, which is exactly what surviving the rebuild means.
            old_g.on_mount = new_g.on_mount.clone();
            // The reconciled VirtualView node carries the NEW build's marker,
            // so the surviving cache must look its view up by that one.
            old_g.view_marker = new_g.view_marker.clone();
            // The overlays are the app's to say on every build. Taken, not
            // copied (the build's cache is dropped after the merge), and
            // adopted through `set_overlays`, which keeps the parts of the
            // lines that did not change: a rebuild that re-declares the same
            // route cuts nothing.
            old_g.on_marker_tap = new_g.on_marker_tap.clone();
            let overlays = core::mem::replace(
                &mut new_g.overlays,
                MapOverlayVec::from_const_slice(&[]),
            );
            old_g.set_overlays(overlays);
        }
    }
    old_data
}

// ────────── Pan + zoom callbacks ─────────────────────────────────────

use azul_core::{
    callbacks::{TimerCallbackReturn, Update},
    task::{Duration, SystemTimeDiff, TerminateTimer, TimerId},
};

use crate::{
    callbacks::CallbackInfo,
    http::{HttpClient, OptionHttpClient},
    thread::{OptionThreadPool, ThreadPool},
    timer::{Timer, TimerCallback, TimerCallbackInfo},
};

// --- User hook: on_viewport_changed (backreference DI, FFI-exposed) ---

/// User hook fired when the user pans or zooms the map.
///
/// Lets app code observe or persist the widget-driven `MapViewport` (which
/// otherwise lives only in the opaque `MapTileCache`).
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Callback input argument of type `MapViewport` (passed as `MapViewport`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type MapViewportChangedCallbackType =
    extern "C" fn(RefAny, CallbackInfo, MapViewport) -> Update;
impl_widget_callback!(
    MapViewportChanged,
    OptionMapViewportChanged,
    MapViewportChangedCallback,
    MapViewportChangedCallbackType
);
azul_core::impl_managed_callback! {
    wrapper:        MapViewportChangedCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: MAP_VIEWPORT_CHANGED_INVOKER,
    invoker_ty:     AzMapViewportChangedCallbackInvoker,
    thunk_fn:       az_map_viewport_changed_callback_thunk,
    setter_fn:      AzApp_setMapViewportChangedCallbackInvoker,
    from_handle_fn: AzMapViewportChangedCallback_createFromHostHandle,
    from_handle_byref_fn: AzMapViewportChangedCallback_createFromHostHandleByref,
    extra_args:     [ viewport: MapViewport ],
}

/// Invoke a map widget's optional `on_viewport_changed` hook with the new
/// viewport, returning the user's `Update` (`DoNothing` if no hook is set).
///
/// `#[must_use]`: the crate denies `unused_must_use`, so a handler that
/// calls the hook and throws its answer away no longer compiles. Every
/// pointer / wheel handler used to do exactly that and return `DoNothing`
/// itself, so an app's `RefreshDom` from the hook never happened — the
/// demo's zoom/centre readout froze during drags and wheel zooms.
#[must_use]
fn invoke_viewport_changed(
    hook: &OptionMapViewportChanged,
    info: &CallbackInfo,
    viewport: MapViewport,
) -> Update {
    match hook {
        OptionMapViewportChanged::Some(h) => h.callback.invoke(h.refany.clone(), *info, viewport),
        OptionMapViewportChanged::None => Update::DoNothing,
    }
}

// --- User hook: on_pin_tap (backreference DI, FFI-exposed) ---

/// User hook fired when the user taps the map (a press + release at ~the same
/// point, no pan/pinch).
///
/// Receives the tapped `MapLatLon` (projected via
/// `MapWidget::latlon_at_px`) so apps can drop a pin without wiring their own
/// tap handling + projection.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Callback input argument of type `MapLatLon` (passed as `MapLatLon`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type MapPinTapCallbackType = extern "C" fn(RefAny, CallbackInfo, MapLatLon) -> Update;
impl_widget_callback!(
    MapPinTap,
    OptionMapPinTap,
    MapPinTapCallback,
    MapPinTapCallbackType
);
azul_core::impl_managed_callback! {
    wrapper:        MapPinTapCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: MAP_PIN_TAP_INVOKER,
    invoker_ty:     AzMapPinTapCallbackInvoker,
    thunk_fn:       az_map_pin_tap_callback_thunk,
    setter_fn:      AzApp_setMapPinTapCallbackInvoker,
    from_handle_fn: AzMapPinTapCallback_createFromHostHandle,
    from_handle_byref_fn: AzMapPinTapCallback_createFromHostHandleByref,
    extra_args:     [ coord: MapLatLon ],
}

/// Invoke a map widget's optional `on_pin_tap` hook with the tapped coordinate.
/// `#[must_use]` for the same reason as [`invoke_viewport_changed`].
#[must_use]
fn invoke_pin_tap(hook: &OptionMapPinTap, info: &CallbackInfo, coord: MapLatLon) -> Update {
    match hook {
        OptionMapPinTap::Some(h) => h.callback.invoke(h.refany.clone(), *info, coord),
        OptionMapPinTap::None => Update::DoNothing,
    }
}

// --- User hook: on_marker_tap (backreference DI, FFI-exposed) ---

/// User hook fired when the user taps a marker (see `MapMarker`), with the
/// marker's `id`.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Unique `u64` identifier of the tapped item or marker (for example `1`).
///
/// # Returns
///
/// `Update` signal telling the runtime whether to rebuild the DOM or redraw (for example `Update::RefreshDom` after changing application state, or `Update::DoNothing`).
pub type MapMarkerTapCallbackType = extern "C" fn(RefAny, CallbackInfo, u64) -> Update;
impl_widget_callback!(
    MapMarkerTap,
    OptionMapMarkerTap,
    MapMarkerTapCallback,
    MapMarkerTapCallbackType
);
azul_core::impl_managed_callback! {
    wrapper:        MapMarkerTapCallback,
    info_ty:        CallbackInfo,
    return_ty:      Update,
    default_ret:    Update::DoNothing,
    invoker_static: MAP_MARKER_TAP_INVOKER,
    invoker_ty:     AzMapMarkerTapCallbackInvoker,
    thunk_fn:       az_map_marker_tap_callback_thunk,
    setter_fn:      AzApp_setMapMarkerTapCallbackInvoker,
    from_handle_fn: AzMapMarkerTapCallback_createFromHostHandle,
    from_handle_byref_fn: AzMapMarkerTapCallback_createFromHostHandleByref,
    extra_args:     [ id: u64 ],
}

/// What a marker's handlers act on: the map's cache and the marker's id.
#[derive(Debug, Clone)]
struct MarkerHandle {
    /// The map's `MapTileCache` dataset.
    cache: RefAny,
    /// The marker's `MapMarker::id`.
    id: u64,
}

/// A press on a marker: the marker takes it. It is remembered as the press
/// in flight and goes no further, so the map under the marker starts no drag
/// and its release drops no pin.
extern "C" fn map_marker_on_press(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some((mut cache, id)) = data
        .downcast_ref::<MarkerHandle>()
        .map(|handle| (handle.cache.clone(), handle.id))
    else {
        return Update::DoNothing;
    };
    if let Some(mut cache) = cache.downcast_mut::<MapTileCache>() {
        cache.pressed_marker = Some(id);
        cache.drag_anchor = None;
        cache.press_origin = None;
    }
    info.stop_propagation();
    Update::DoNothing
}

/// A release on a marker: the tap of the marker the press was on fires the
/// map's `on_marker_tap` hook with its id, and the hook's answer is the
/// release's. The press stays remembered until the map's own release clears
/// it, so that release drops no pin either.
extern "C" fn map_marker_on_release(mut data: RefAny, info: CallbackInfo) -> Update {
    let Some((mut cache, id)) = data
        .downcast_ref::<MarkerHandle>()
        .map(|handle| (handle.cache.clone(), handle.id))
    else {
        return Update::DoNothing;
    };
    let hook = match cache.downcast_ref::<MapTileCache>() {
        Some(c) if c.pressed_marker == Some(id) => c.on_marker_tap.clone(),
        _ => return Update::DoNothing,
    };
    // The cache is released while the hook runs: it is app code and may reach
    // back into this map.
    match hook {
        OptionMapMarkerTap::Some(hook) => hook.callback.invoke(hook.refany, info, id),
        OptionMapMarkerTap::None => Update::DoNothing,
    }
}

/// A press or a release on a marker's popup is the card's (its buttons have
/// had it by now): it goes no further, so it neither drags the map nor drops
/// a pin.
extern "C" fn map_popup_keeps_its_press(_data: RefAny, mut info: CallbackInfo) -> Update {
    info.stop_propagation();
    Update::DoNothing
}

// --- User hook: on_mount (backreference DI, FFI-exposed) ---

/// Resource configuration passed to `MapWidget::set_on_mount` (by default each tile request opens its own HTTP connection and thread).
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct MapSetup {
    /// Connection pool for tile downloads. `None`: one connection per tile.
    pub http_client: OptionHttpClient,
    /// Workers that run tile downloads. `None`: one thread per tile.
    pub thread_pool: OptionThreadPool,
    /// Most tiles downloading at once. 0 = no limit (at most 16 are started
    /// per pass).
    pub max_in_flight: u32,
    /// The folder the map keeps its downloaded tiles in across restarts
    /// (`disk_cache`); empty keeps them in memory only. Every fetch is
    /// handed it (`TileFetchInit::cache_dir`).
    pub disk_cache_dir: AzString,
    /// The most bytes that folder holds before the least recently used tiles
    /// go; 0 = `disk_cache::DEFAULT_DISK_CACHE_BYTES`.
    pub disk_cache_max_bytes: u64,
    /// Tiles the app ships, as the tile server serves them (the world at
    /// zoom 0 and 1, say): the map holds them from mount on as tiles it
    /// already has, never downloads them, and keeps them drawn as the ground
    /// of last resort under every tile that has not arrived
    /// (`MapTileCache::install_seed_tiles`).
    pub seed_tiles: MapSeedTileVec,
}

/// A tile an app ships with its map: which one, and its bytes as the
/// layer's tile server serves them (an MVT tile for a vector layer). See
/// `MapSetup::seed_tiles`.
#[derive(Debug, Clone, PartialEq)]
#[repr(C)]
pub struct MapSeedTile {
    /// Slippy-map tile coordinate (`z`, `x`, `y`).
    pub tile: MapTileId,
    /// Encoded raster/vector tile bytes pre-seeded into the offline tile cache.
    pub bytes: azul_css::U8Vec,
}

azul_css::impl_option!(
    MapSeedTile,
    OptionMapSeedTile,
    copy = false,
    [Debug, Clone, PartialEq]
);
azul_css::impl_vec!(
    MapSeedTile,
    MapSeedTileVec,
    MapSeedTileVecDestructor,
    MapSeedTileVecDestructorType,
    MapSeedTileVecSlice,
    OptionMapSeedTile
);
azul_css::impl_vec_clone!(MapSeedTile, MapSeedTileVec, MapSeedTileVecDestructor);
azul_css::impl_vec_debug!(MapSeedTile, MapSeedTileVec);
azul_css::impl_vec_mut!(MapSeedTile, MapSeedTileVec);
azul_css::impl_vec_partialeq!(MapSeedTile, MapSeedTileVec);

impl azul_core::host_invoker::HostOut for MapSetup {
    /// Shares nothing: owns no pool, no thread.
    fn unwritten() -> Self {
        Self::new()
    }
}

impl Default for MapSetup {
    fn default() -> Self {
        Self::new()
    }
}

impl MapSetup {
    /// A setup that shares nothing and limits nothing
    ///
    /// # Returns
    ///
    /// A newly constructed `MapSetup` instance ready for configuration or use.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            http_client: OptionHttpClient::None,
            thread_pool: OptionThreadPool::None,
            max_in_flight: 0,
            disk_cache_dir: AzString::from_const_str(""),
            disk_cache_max_bytes: 0,
            seed_tiles: MapSeedTileVec::from_const_slice(&[]),
        }
    }

    /// Download tiles through a shared connection pool
    #[must_use]
    pub fn with_http_client(mut self, client: HttpClient) -> Self {
        self.http_client = OptionHttpClient::Some(client);
        self
    }

    /// Run tile downloads on a shared thread pool
    #[must_use]
    pub fn with_thread_pool(mut self, pool: ThreadPool) -> Self {
        self.thread_pool = OptionThreadPool::Some(pool);
        self
    }

    /// Limit how many tiles download at once (0 = no limit)
    #[must_use]
    pub const fn with_max_in_flight(mut self, max_in_flight: u32) -> Self {
        self.max_in_flight = max_in_flight;
        self
    }

    /// Caches downloaded map tiles in `dir` up to `max_bytes` (`0` uses 256 MB).
    #[must_use]
    pub fn with_disk_cache(mut self, dir: AzString, max_bytes: u64) -> Self {
        self.disk_cache_dir = dir;
        self.disk_cache_max_bytes = max_bytes;
        self
    }

    /// Bundles an offline fallback tile for `tile` used immediately before network fetches complete.
    #[must_use]
    pub fn with_seed_tile(mut self, tile: MapTileId, bytes: azul_css::U8Vec) -> Self {
        self.seed_tiles.push(MapSeedTile { tile, bytes });
        self
    }
}

/// User hook fired when the map is mounted: receives the map's current
/// `MapSetup` and returns the one its tile fetches should use.
///
/// # Arguments
///
/// * Caller-owned state wrapped in a `RefAny` (for example `RefAny::new(MyState::default())`, downcast inside the callback).
/// * Mutable window and event context (`CallbackInfo`) for querying DOM state, layout bounds, timers, or window actions.
/// * Initial configuration `MapSetup` proposed when mounting the widget.
///
/// # Returns
///
/// Adjusted `MapSetup` (center coordinates, zoom level, tile URL, or attribution) applied to the tile fetcher.
pub type MapMountCallbackType = extern "C" fn(RefAny, CallbackInfo, MapSetup) -> MapSetup;
impl_widget_callback!(
    MapMount,
    OptionMapMount,
    MapMountCallback,
    MapMountCallbackType
);
azul_core::impl_managed_callback! {
    wrapper:        MapMountCallback,
    info_ty:        CallbackInfo,
    return_ty:      MapSetup,
    default_ret:    MapSetup::new(),
    invoker_static: MAP_MOUNT_INVOKER,
    invoker_ty:     AzMapMountCallbackInvoker,
    thunk_fn:       az_map_mount_callback_thunk,
    setter_fn:      AzApp_setMapMountCallbackInvoker,
    from_handle_fn: AzMapMountCallback_createFromHostHandle,
    from_handle_byref_fn: AzMapMountCallback_createFromHostHandleByref,
    extra_args:     [ setup: MapSetup ],
}

/// Everything a map needs before its first fetch, done once it is in the tree
/// rather than while `layout()` describes it: the built-in tile worker, then
/// whatever the app's `on_mount` hook wants the fetches to run on.
fn mount_map(data: &mut RefAny, info: &CallbackInfo) {
    let widgets = widget_settings(info);
    let (hook, setup) = {
        let Some(mut cache) = data.downcast_mut::<MapTileCache>() else {
            return;
        };
        if cache.fetch_callback.is_none() {
            cache.fetch_callback = MAP_TILE_FETCHER.get().cloned();
        }
        cache.debug = widgets.map_debug;
        cache.stats = widgets.map_stats;
        (cache.on_mount.clone(), cache.setup.clone())
    };
    let OptionMapMount::Some(hook) = hook else {
        return;
    };
    // The cache is released while the hook runs: it is app code and may reach
    // back into this map.
    let setup = hook.callback.invoke(hook.refany, *info, setup);
    if let Some(mut cache) = data.downcast_mut::<MapTileCache>() {
        cache.setup = setup;
        cache.install_seed_tiles();
    }
}

/// The tail every viewport-changing handler shares: fire the user's
/// `on_viewport_changed` hook and RETURN ITS `Update`.
///
/// A hook that asks for `RefreshDom` gets it — the merge callback keeps the
/// tile cache across the rebuild and the full layout path re-invokes the
/// `VirtualView`. A hook that answers `DoNothing` (or no hook at all) gets
/// the cheap in-place re-render instead, so the new viewport's tiles compute
/// without a DOM rebuild (see `map_tile_writeback` for why that path avoids
/// `RefreshDom`). Doing both on a `RefreshDom` would render the view twice.
/// The in-place re-render is THIS map's view (`view_marker`, the cache's),
/// not every view in the window.
fn finish_viewport_change(
    hook: &OptionMapViewportChanged,
    info: &mut CallbackInfo,
    viewport: MapViewport,
    view_marker: AzString,
) -> Update {
    let user = invoke_viewport_changed(hook, info, viewport);
    if user == Update::DoNothing {
        rerender_marked_view(Some(view_marker), info);
    }
    user
}

/// [`MapWidget::update_camera`] on the map's dataset. The tiles are wanted
/// here, not only in the next render, because the render cannot spawn a
/// fetch: queued now, they start in this very callback.
fn move_camera(data: &mut RefAny, info: &mut CallbackInfo, viewport: MapViewport) -> bool {
    {
        let Some(mut cache) = data.downcast_mut::<MapTileCache>() else {
            return false;
        };
        let min = f32::from(cache.layer.min_zoom);
        let max = f32::from(cache.layer.max_zoom);
        let zoom = if viewport.zoom.is_finite() { viewport.zoom.clamp(min, max) } else { cache.viewport.zoom };
        cache.viewport = MapViewport {
            zoom,
            bearing_deg: normalize_bearing(viewport.bearing_deg),
            pitch_deg: clamp_pitch(viewport.pitch_deg),
            ..viewport
        };
        let (width, height) = cache.view_size;
        if width > 0.0 && height > 0.0 {
            let vp = cache.viewport;
            let layer = cache.layer.clone();
            let look = cache.current_look();
            let bounds = azul_core::geom::LogicalSize::new(width, height);
            cache.want_tiles(map_wanted_tiles(&vp, bounds, &layer), look);
        }
    }
    spawn_pending_tile_fetches(data, info);
    rerender_map_view(data, info);
    true
}

/// [`MapWidget::update_overlays`] on the map's dataset.
fn replace_overlays(data: &mut RefAny, info: &mut CallbackInfo, overlays: MapOverlayVec) -> bool {
    {
        let Some(mut cache) = data.downcast_mut::<MapTileCache>() else {
            return false;
        };
        cache.set_overlays(overlays);
    }
    rerender_map_view(data, info);
    true
}

/// Pointer down → record the drag anchor. The widget knows nothing
/// about the user's overall state `RefAny` - only its own dataset -
/// so the anchor lives in `MapTileCache::drag_anchor`.
extern "C" fn map_on_pointer_down(mut data: RefAny, info: CallbackInfo) -> Update {
    #[cfg(feature = "std")]
    if widget_settings(&info).map_debug {
        eprintln!("[map] pointer_down fired");
    }
    let pos = match info.get_cursor_relative_to_node().into_option() {
        Some(p) => azul_core::geom::LogicalPosition::new(p.x, p.y),
        None => return Update::DoNothing,
    };
    if let Some(mut cache) = data.downcast_mut::<MapTileCache>() {
        // A press a marker took is the marker's: it starts no drag and no tap
        // of the map (should it reach here at all).
        if cache.pressed_marker.is_some() {
            return Update::DoNothing;
        }
        cache.drag_anchor = Some(pos);
        cache.press_origin = Some(pos);
    }
    Update::DoNothing
}

/// Pointer move during an active drag → translate the pixel delta
/// into a lat/lon delta via the Web Mercator inverse and update
/// `viewport.centre_lat_deg / centre_lon_deg`. Updates the anchor so
/// the next move computes a fresh delta.
///
/// If a pinch gesture is in flight (two fingers on the widget), the
/// pan branch is skipped and the move event drives zoom instead -
/// `dz = log2(scale / pinch_anchor)`, the ratio of the gesture's cumulative
/// scale to its previous update (1.0 when the update begins the gesture).
/// The anchor then holds this update's scale, so the gesture stays
/// continuous across many frames.
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
extern "C" fn map_on_pointer_move(mut data: RefAny, mut info: CallbackInfo) -> Update {
    #[cfg(feature = "std")]
    if widget_settings(&info).map_debug {
        let dragging = data
            .downcast_ref::<MapTileCache>()
            .is_some_and(|c| c.drag_anchor.is_some());
        eprintln!("[map] pointer_move fired (dragging={dragging})");
    }
    // Active pinch wins over single-finger pan.
    if let Some(pinch) = info.get_pinch().into_option() {
        let Some(mut cache) = data.downcast_mut::<MapTileCache>() else {
            return Update::DoNothing;
        };
        // The scale is cumulative since the gesture began: zoom by its ratio
        // to the gesture's previous update. Reading an update's scale on its
        // own, or comparing across two gestures, is what made the trackpad
        // pinch jitter between zooming in and out.
        let previous = if pinch.began {
            1.0
        } else {
            cache.pinch_anchor.unwrap_or(1.0)
        };
        let usable = |s: f32| s.is_finite() && s > 0.0;
        if usable(previous) && usable(pinch.scale) {
            let dz = (pinch.scale / previous).log2();
            let min = f32::from(cache.layer.min_zoom);
            let max = f32::from(cache.layer.max_zoom);
            cache.viewport.zoom = (cache.viewport.zoom + dz).clamp(min, max);
            cache.pinch_anchor = Some(pinch.scale);
        }
        // Pinch is exclusive with pan — clear the drag anchor so the
        // pinch end doesn't accidentally drop into a pan.
        cache.drag_anchor = None;
        let hook = cache.on_viewport_changed.clone();
        let vp = cache.viewport;
        let marker = cache.view_marker.clone();
        drop(cache);
        keep_fading(&mut data, &mut info);
        return finish_viewport_change(&hook, &mut info, vp, marker);
    }

    let pos = match info.get_cursor_relative_to_node().into_option() {
        Some(p) => azul_core::geom::LogicalPosition::new(p.x, p.y),
        None => return Update::DoNothing,
    };
    let Some(mut cache_guard) = data.downcast_mut::<MapTileCache>() else {
        return Update::DoNothing;
    };
    // A camera drag (right button held) tilts / rotates instead of panning.
    if let Some(tilt_anchor) = cache_guard.tilt_anchor {
        let (ddx, ddy) = (pos.x - tilt_anchor.x, pos.y - tilt_anchor.y);
        if ddx.abs() < 0.5 && ddy.abs() < 0.5 {
            return Update::DoNothing;
        }
        let (bearing, pitch) = camera_drag(
            cache_guard.viewport.bearing_deg,
            cache_guard.viewport.pitch_deg,
            ddx,
            ddy,
        );
        cache_guard.viewport.bearing_deg = bearing;
        cache_guard.viewport.pitch_deg = pitch;
        cache_guard.tilt_anchor = Some(pos);
        let hook = cache_guard.on_viewport_changed.clone();
        let vp = cache_guard.viewport;
        let marker = cache_guard.view_marker.clone();
        drop(cache_guard);
        keep_fading(&mut data, &mut info);
        return finish_viewport_change(&hook, &mut info, vp, marker);
    }
    let Some(anchor) = cache_guard.drag_anchor else {
        return Update::DoNothing; // no active drag
    };

    if (pos.x - anchor.x).abs() < 0.5 && (pos.y - anchor.y).abs() < 0.5 {
        return Update::DoNothing;
    }
    // The ground under the finger follows it: both points go back through
    // the camera onto the grid, and the centre moves by the grid's delta. On
    // the flat map that is the screen's delta; on a turned or tilted one a
    // drag to the right moves the ground the way the screen shows it. A point
    // above the horizon has no ground, and the step is skipped.
    let size = info
        .get_hit_node_rect()
        .map(|r| (r.size.width, r.size.height))
        .filter(|(w, h)| *w > 0.0 && *h > 0.0)
        .unwrap_or(cache_guard.view_size);
    let screen = |p: azul_core::geom::LogicalPosition| (f64::from(p.x), f64::from(p.y));
    let (dx_px, dy_px) = match overlay::MapCamera::of(&cache_guard.viewport, size.0, size.1) {
        None => (f64::from(pos.x - anchor.x), f64::from(pos.y - anchor.y)),
        Some(camera) => {
            if let (Some(from), Some(to)) =
                (camera.unproject(screen(anchor)), camera.unproject(screen(pos)))
            {
                (to.0 - from.0, to.1 - from.1)
            } else {
                cache_guard.drag_anchor = Some(pos);
                return Update::DoNothing;
            }
        }
    };

    let (new_lon, new_lat) = pan_viewport(
        cache_guard.viewport.centre_lat_deg,
        cache_guard.viewport.centre_lon_deg,
        f64::from(cache_guard.viewport.zoom),
        dx_px,
        dy_px,
    );
    cache_guard.viewport.centre_lon_deg = new_lon;
    cache_guard.viewport.centre_lat_deg = new_lat;
    cache_guard.drag_anchor = Some(pos);

    let hook = cache_guard.on_viewport_changed.clone();
    let vp = cache_guard.viewport;
    let marker = cache_guard.view_marker.clone();
    drop(cache_guard);
    keep_fading(&mut data, &mut info);
    finish_viewport_change(&hook, &mut info, vp, marker)
}

/// A right-button drag moves the camera: horizontal pixels turn the
/// bearing (0.5 deg/px, clockwise when dragging right), vertical pixels
/// change the pitch (dragging UP tilts the view — `MapLibre`'s direction),
/// clamped to `0..=MAX_PITCH_DEG`. Pure, so the convention is pinned by a
/// test and shared by every backend.
#[must_use]
pub fn camera_drag(bearing_deg: f32, pitch_deg: f32, dx_px: f32, dy_px: f32) -> (f32, f32) {
    const DEG_PER_PX: f32 = 0.5;
    (
        normalize_bearing(bearing_deg + dx_px * DEG_PER_PX),
        clamp_pitch(pitch_deg - dy_px * DEG_PER_PX),
    )
}

/// Right button down on the canvas: start a camera drag (tilt / rotate).
extern "C" fn map_on_tilt_down(mut data: RefAny, info: CallbackInfo) -> Update {
    let pos = match info.get_cursor_relative_to_node().into_option() {
        Some(p) => azul_core::geom::LogicalPosition::new(p.x, p.y),
        None => return Update::DoNothing,
    };
    if let Some(mut cache) = data.downcast_mut::<MapTileCache>() {
        cache.tilt_anchor = Some(pos);
        // a camera drag is not a pan and not a tap
        cache.drag_anchor = None;
        cache.press_origin = None;
    }
    Update::DoNothing
}

/// Right button up: end the camera drag.
extern "C" fn map_on_tilt_up(mut data: RefAny, _info: CallbackInfo) -> Update {
    if let Some(mut cache) = data.downcast_mut::<MapTileCache>() {
        cache.tilt_anchor = None;
    }
    Update::DoNothing
}

/// A two-finger rotate gesture turns the bearing by the detected angle.
extern "C" fn map_on_rotate_gesture(mut data: RefAny, mut info: CallbackInfo) -> Update {
    let Some(rotation) = info.get_rotation().into_option() else {
        return Update::DoNothing;
    };
    let Some(mut cache_guard) = data.downcast_mut::<MapTileCache>() else {
        return Update::DoNothing;
    };
    let delta = rotation.angle_radians.to_degrees();
    if !delta.is_finite() || delta.abs() < 0.01 {
        return Update::DoNothing;
    }
    cache_guard.viewport.bearing_deg = normalize_bearing(cache_guard.viewport.bearing_deg + delta);
    let hook = cache_guard.on_viewport_changed.clone();
    let vp = cache_guard.viewport;
    let marker = cache_guard.view_marker.clone();
    drop(cache_guard);
    keep_fading(&mut data, &mut info);
    finish_viewport_change(&hook, &mut info, vp, marker)
}

/// Pointer up / pointer leave → end the drag *and* the pinch. Either
/// can be in flight (and pinch supersedes pan in the move handler);
/// clear both anchors on release.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma;
                                   // keep explicit a*b+c
extern "C" fn map_on_pointer_up(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // Cursor + container size for tap projection (read before borrowing data).
    let up_pos = info
        .get_cursor_relative_to_node()
        .into_option()
        .map(|p| azul_core::geom::LogicalPosition::new(p.x, p.y));
    let container = info
        .get_hit_node_rect()
        .map_or(azul_core::geom::LogicalSize::new(0.0, 0.0), |r| r.size);
    let (press, viewport, hook) = data.downcast_mut::<MapTileCache>().map_or_else(
        || (None, MapViewport::default(), OptionMapPinTap::None),
        |mut cache| {
            // The release of a press a marker took: the marker's own release
            // handler fired its hook, so this is no tap of the map.
            let marker_press = cache.pressed_marker.take().is_some();
            let press = if marker_press { None } else { cache.press_origin };
            let out = (press, cache.viewport, cache.on_pin_tap.clone());
            cache.drag_anchor = None;
            cache.pinch_anchor = None;
            cache.press_origin = None;
            // a pointer leaving the canvas ends a camera drag too
            cache.tilt_anchor = None;
            out
        },
    );
    // A press + release at ~the same point (no pan/pinch) is a tap: project it
    // to lat/lon and fire the user's on_pin_tap hook — and carry its answer
    // out, so a hook that drops a pin with `RefreshDom` sees the pin now, not
    // after the next unrelated rebuild.
    let mut user = Update::DoNothing;
    if let (Some(origin), Some(up)) = (press, up_pos) {
        let dx = f64::from(up.x - origin.x);
        let dy = f64::from(up.y - origin.y);
        if dx * dx + dy * dy < 36.0 {
            let coord = MapWidget::latlon_at_px(viewport, up, container);
            user = invoke_pin_tap(&hook, &info, coord);
        }
    }
    // After a pan / pinch settles, kick off fetches for any tiles the new
    // viewport needs. (Only a `CallbackInfo`-bearing callback can spawn them.)
    spawn_pending_tile_fetches(&mut data, &mut info);
    // Re-render in place so Fetching/Ready states show as tiles arrive. The
    // worker writebacks will trigger further re-renders themselves. A hook
    // that asked for a rebuild gets the re-render from the full path instead.
    if user == Update::DoNothing {
        rerender_map_view(&mut data, &mut info);
    }
    user
}

/// Mouse-wheel / trackpad scroll over the map = ZOOM (Leaflet / Google-Maps
/// convention), not content scroll. The map's `VirtualView` has no scroll overflow,
/// so the framework's queued wheel deltas would otherwise be wasted - drain them
/// and apply as a zoom step, then queue + spawn the tiles the new zoom needs and
/// re-render in place.
extern "C" fn map_on_scroll(mut data: RefAny, mut info: CallbackInfo) -> Update {
    // Wheel delta that triggered this Scroll callback (sign = direction). The map
    // is not a scroll container, so this comes from the per-pass wheel delta, not
    // the scroll-physics input queue (which only feeds scrollable nodes).
    let dy: f32 = {
        let hn = info.get_hit_node();
        hn.node.into_crate_internal().map_or(0.0, |nid| {
            info.get_scroll_delta(hn.dom, nid).map_or(0.0, |d| d.y)
        })
    };
    #[cfg(feature = "std")]
    if widget_settings(&info).map_debug {
        eprintln!("[map] scroll fired dy={dy}");
    }
    if dy == 0.0 {
        return Update::DoNothing;
    }
    // THE WHEEL HAS ONE CONSUMER. The map is about to zoom on this gesture,
    // so the page it sits in must not scroll as well — Leaflet vetoes the
    // wheel for exactly this reason. The container scroll was queued against
    // the innermost scrollable ancestor at ingress
    // (`ScrollManager::record_scroll_from_hit_test`) before this callback
    // could see the delta, and `preventDefault` is the only thing that takes
    // it back; `stop_propagation` only silences other callbacks. A map that
    // declines the gesture (dy == 0, above) leaves the page alone to scroll.
    info.prevent_default();
    // The grid's on-screen rect is the widget size (needed to recompute the tiles
    // the new zoom needs).
    let bounds = info
        .get_hit_node_rect()
        .map_or(azul_core::geom::LogicalSize::new(0.0, 0.0), |r| r.size);
    let (vp, hook, marker) = {
        let Some(mut cache) = data.downcast_mut::<MapTileCache>() else {
            return Update::DoNothing;
        };
        let min = f32::from(cache.layer.min_zoom);
        let max = f32::from(cache.layer.max_zoom);
        // Wheel-up (dy > 0) zooms IN, wheel-down zooms OUT (Leaflet /
        // Google-Maps). Proportional to the delta and bounded per event —
        // see `wheel_zoom_step` for why `signum() * 0.5` was a runaway.
        let dz = wheel_zoom_step(dy);
        cache.viewport.zoom = (cache.viewport.zoom + dz).clamp(min, max);
        let vp = cache.viewport;
        let layer = cache.layer.clone();
        let look = cache.current_look();
        cache.want_tiles(map_wanted_tiles(&vp, bounds, &layer), look);
        (
            vp,
            cache.on_viewport_changed.clone(),
            cache.view_marker.clone(),
        )
    };
    spawn_pending_tile_fetches(&mut data, &mut info);
    keep_fading(&mut data, &mut info);
    finish_viewport_change(&hook, &mut info, vp, marker)
}

/// Wheel pixels per zoom level: one mouse notch (3 lines × 20 px on every
/// desktop backend) is half a level, the feel the map always had.
const WHEEL_PX_PER_ZOOM_LEVEL: f32 = 120.0;
/// No single wheel event moves more than this, whatever its delta.
const MAX_ZOOM_STEP_PER_WHEEL_EVENT: f32 = 0.5;

/// Wheel / trackpad delta (px, sign = direction) → zoom-level step.
///
/// A trackpad reports one two-finger flick as dozens of small precise
/// deltas plus a momentum tail — 20-40 events. The old `dy.signum() * 0.5`
/// charged every one of them a full half-level, so one flick ran from zoom
/// 2 to the layer's cap (where "+" then did nothing: the first symptom the
/// user reported). Proportional to the delta and bounded per event, a 60 px
/// notch is still 0.5, a 300 px flick is 2.5 levels, and a momentum tail of
/// 2-px events barely moves.
fn wheel_zoom_step(dy_px: f32) -> f32 {
    if !dy_px.is_finite() {
        return 0.0;
    }
    (dy_px / WHEEL_PX_PER_ZOOM_LEVEL).clamp(
        -MAX_ZOOM_STEP_PER_WHEEL_EVENT,
        MAX_ZOOM_STEP_PER_WHEEL_EVENT,
    )
}

fn wrap_lon(lon: f64) -> f64 {
    // `rem_euclid` (not `%`) so even large negative deltas normalise:
    // `%` follows the dividend's sign and would leak values < -180.
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

// ────────── Web-Mercator (WGS-84 ↔ XYZ tile space) ───────────────────
//
// `tile_count` is `2^zoom`. Tile-space x grows east (0 at lon -180,
// `tile_count` at lon +180); y grows south (0 at the north edge
// ~85.05°, `tile_count` at the south edge). These four functions are
// exact inverses of each other and are the single source of truth for
// the widget's projection — `map_widget_render` forward-projects the
// viewport centre through them; tap-to-pin will inverse-project taps.

/// The steepest tilt the camera allows (`MapLibre`'s default maximum).
pub const MAX_PITCH_DEG: f32 = 60.0;

/// `pitch_deg` clamped to `0..=MAX_PITCH_DEG` (NaN -> 0).
#[must_use]
#[allow(clippy::missing_const_for_fn)] // `f32::clamp` is not const on the CI toolchain
pub fn clamp_pitch(pitch_deg: f32) -> f32 {
    if pitch_deg.is_finite() {
        pitch_deg.clamp(0.0, MAX_PITCH_DEG)
    } else {
        0.0
    }
}

/// `bearing_deg` wrapped into `-180..180` (NaN -> 0).
#[must_use]
pub const fn normalize_bearing(bearing_deg: f32) -> f32 {
    if !bearing_deg.is_finite() {
        return 0.0;
    }
    let mut b = bearing_deg % 360.0;
    if b >= 180.0 {
        b -= 360.0;
    } else if b < -180.0 {
        b += 360.0;
    }
    b
}

/// The CSS transform that tilts / rotates the tile canvas for a viewport,
/// `None` for the flat view (no transform, no layer promotion, no cost).
/// `perspective()` is the camera distance — 1.5x the larger viewport side,
/// a natural "standing above the map" look; `rotateX` leans the top edge
/// away (`MapLibre`'s pitch), `rotate` applies the bearing; all about the
/// canvas centre.
#[must_use]
pub fn camera_transform_css(
    viewport: &MapViewport,
    width_px: f32,
    height_px: f32,
) -> Option<String> {
    let (distance, pitch, bearing) = camera_angles(viewport, width_px, height_px)?;
    Some(format!(
        "transform: perspective({distance:.0}px) rotateX({pitch:.2}deg) rotate({bearing:.2}deg); \
         transform-origin: 50% 50%;"
    ))
}

/// The camera's distance (px), pitch and bearing (degrees) for a view, rounded
/// the way the grid's CSS writes them; `None` for the flat view. The CSS and
/// the overlays' camera (`MapCamera`) both read these, so a marker is placed
/// with exactly the transform the tiles are drawn with.
fn camera_angles(viewport: &MapViewport, width_px: f32, height_px: f32) -> Option<(f32, f32, f32)> {
    let pitch = clamp_pitch(viewport.pitch_deg);
    let bearing = normalize_bearing(viewport.bearing_deg);
    if pitch.abs() < 0.01 && bearing.abs() < 0.01 {
        return None;
    }
    let distance = (width_px.max(height_px) * 1.5).max(100.0).round();
    let hundredths = |v: f32| (v * 100.0).round() / 100.0;
    Some((distance, hundredths(pitch), hundredths(bearing)))
}

/// How much MORE of the flat plane a tilted / rotated camera can see than
/// the straight-down one, as `(width, height)` multipliers for the tile
/// range: a rotation's axis-aligned bounding box (`w|cos| + h|sin|`), and
/// a pitch that shows the far ground at the top (up to 2x the rows at
/// [`MAX_PITCH_DEG`]). `(1, 1)` for the flat view.
#[must_use]
pub fn camera_overscan(viewport: &MapViewport, width_px: f32, height_px: f32) -> (f32, f32) {
    let pitch = clamp_pitch(viewport.pitch_deg);
    let bearing = normalize_bearing(viewport.bearing_deg);
    if pitch.abs() < 0.01 && bearing.abs() < 0.01 {
        return (1.0, 1.0);
    }
    let (w, h) = (width_px.max(1.0), height_px.max(1.0));
    let (s, c) = bearing.to_radians().sin_cos();
    let rot_w = (w * c.abs() + h * s.abs()) / w;
    let rot_h = (w * s.abs() + h * c.abs()) / h;
    let tilt = 1.0 + pitch / MAX_PITCH_DEG;
    (rot_w * (1.0 + pitch / (2.0 * MAX_PITCH_DEG)), rot_h * tilt)
}

/// Longitude (deg) → fractional tile-x at the given `tile_count`.
fn lon_to_tile_x(lon_deg: f64, tile_count: f64) -> f64 {
    (lon_deg + 180.0) / 360.0 * tile_count
}

/// Latitude (deg) → fractional tile-y at the given `tile_count`.
fn lat_to_tile_y(lat_deg: f64, tile_count: f64) -> f64 {
    let lat_rad = lat_deg.to_radians();
    let mercator = (1.0 - (lat_rad.tan() + 1.0 / lat_rad.cos()).ln() / core::f64::consts::PI) / 2.0;
    mercator * tile_count
}

/// Fractional tile-x → longitude (deg). Inverse of [`lon_to_tile_x`].
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma;
                                   // keep explicit a*b+c
fn tile_x_to_lon(x: f64, tile_count: f64) -> f64 {
    x / tile_count * 360.0 - 180.0
}

/// Fractional tile-y → latitude (deg). Inverse of [`lat_to_tile_y`].
fn tile_y_to_lat(y: f64, tile_count: f64) -> f64 {
    let n = core::f64::consts::PI * (1.0 - 2.0 * y / tile_count);
    n.sinh().atan().to_degrees()
}

/// Where `coord` lies on the flat tile grid of a `width` x `height` view at
/// `viewport`, in the grid's px (the view's centre is the viewport's centre).
/// Of the place's copies around the world, the one nearest the centre.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
fn grid_point(viewport: &MapViewport, coord: MapLatLon, width: f32, height: f32) -> (f64, f64) {
    let world = 256.0_f64 * 2.0_f64.powf(f64::from(viewport.zoom));
    let mut du = lon_to_tile_x(coord.lon_deg, 1.0) - lon_to_tile_x(viewport.centre_lon_deg, 1.0);
    du -= du.round();
    let dv = lat_to_tile_y(coord.lat_deg, 1.0) - lat_to_tile_y(viewport.centre_lat_deg, 1.0);
    (
        f64::from(width) * 0.5 + du * world,
        f64::from(height) * 0.5 + dv * world,
    )
}

/// Apply a drag of `(dx_px, dy_px)` screen pixels to a viewport centre,
/// returning the new `(centre_lon_deg, centre_lat_deg)`. Dragging right
/// (+dx) pans the map content right, i.e. recentres on a *lower* longitude
/// (hence the minus). Latitude uses the small-angle Mercator approximation
/// (`d_lat ≈ dy·cos(lat)·360/world`), accurate to a few metres at city
/// zooms; the exact inverse only matters for very long drags near the
/// poles. Longitude wraps to [-180, 180); latitude clamps to the
/// Web-Mercator ±85.05° limit. The shared, unit-tested core of
/// `map_on_pointer_move`.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(clippy::similar_names)] // domain-standard coordinate/geometry/short-lived names
fn pan_viewport(
    centre_lat_deg: f64,
    centre_lon_deg: f64,
    zoom: f64,
    dx_px: f64,
    dy_px: f64,
) -> (f64, f64) {
    // World pixels at the current fractional zoom (256 px / tile).
    let world_px = 256.0 * (2.0_f64).powf(zoom);
    let d_lon = -dx_px * 360.0 / world_px;
    let d_lat = dy_px * 360.0 / world_px * centre_lat_deg.to_radians().cos();
    let new_lon = wrap_lon(centre_lon_deg + d_lon);
    let new_lat = (centre_lat_deg + d_lat).clamp(-85.0, 85.0);
    (new_lon, new_lat)
}

// ────────── Map labels — the tile's text, laid out over the tiles ─────────

/// Opens the block of `<text>` labels the tile decoder
/// (`azul_dll::desktop::extra::map::svg::features_to_svg`) puts at the end of
/// a tile's SVG, right before `</svg>`.
///
/// The tile rasteriser draws no text, and a label baked into a tile's
/// pixels would be clipped at the tile's edge, scaled with fractional zoom
/// and turned with the camera. So the render cuts the block out
/// ([`split_tile_svg`]), rasterises the geometry, and lays the labels out
/// itself: real text over the whole grid, decluttered across tiles.
pub const TILE_LABELS_OPEN: &str = "<g id=\"labels\">";

/// One label a decoded tile carries.
#[derive(Debug, Clone, PartialEq)]
pub struct TileLabel {
    /// The anchor (the label's middle) in the tile's 0..256 pixel space.
    pub x: f32,
    pub y: f32,
    pub text: String,
    /// CSS px.
    pub size: f32,
    /// The ink and the halo around it (CSS colours).
    pub fill: String,
    pub halo: String,
    /// Lower claims space first (countries before towns before shops).
    pub priority: i32,
    /// The MVT layer it came from (`place`, `poi`, `housenumber`, ...).
    pub kind: String,
    pub italic: bool,
    /// Degrees, clockwise: the road a road name runs along; 0 = upright.
    pub angle: f32,
}

/// A tile's SVG as the rasteriser's geometry (the label block cut out, still
/// one whole `<svg>`) and the labels that were in it. An SVG without a
/// label block is returned as it is.
#[must_use]
pub fn split_tile_svg(svg: &str) -> (alloc::borrow::Cow<'_, str>, Vec<TileLabel>) {
    match svg.find(TILE_LABELS_OPEN) {
        None => (alloc::borrow::Cow::Borrowed(svg), Vec::new()),
        Some(at) => {
            let mut geometry = String::with_capacity(at + 6);
            geometry.push_str(&svg[..at]);
            geometry.push_str("</svg>");
            (
                alloc::borrow::Cow::Owned(geometry),
                parse_tile_labels(&svg[at..]),
            )
        }
    }
}

/// The `<text>` elements of a label block. A malformed element ends the
/// scan; one without a position or a text is skipped.
#[must_use]
pub fn parse_tile_labels(block: &str) -> Vec<TileLabel> {
    let mut out = Vec::new();
    let mut rest = block;
    while let Some(start) = rest.find("<text ") {
        let after = &rest[start + "<text ".len()..];
        let Some(tag_end) = after.find('>') else {
            break;
        };
        let attrs = &after[..tag_end];
        let body = &after[tag_end + 1..];
        let Some(close) = body.find("</text>") else {
            break;
        };
        let text = xml_unescape(&body[..close]);
        rest = &body[close + "</text>".len()..];
        let num = |name: &str| {
            svg_attr(attrs, name)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
        };
        let (Some(x), Some(y)) = (num("x"), num("y")) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        out.push(TileLabel {
            x,
            y,
            text,
            size: num("font-size")
                .filter(|s| *s > 0.0 && *s < 64.0)
                .unwrap_or(11.0),
            fill: svg_attr(attrs, "fill").map_or_else(|| "#333333".to_string(), xml_unescape),
            halo: svg_attr(attrs, "stroke").map_or_else(|| "#ffffff".to_string(), xml_unescape),
            priority: svg_attr(attrs, "data-priority")
                .and_then(|v| v.trim().parse::<i32>().ok())
                .unwrap_or(i32::MAX / 2),
            kind: svg_attr(attrs, "data-kind").map(xml_unescape).unwrap_or_default(),
            italic: svg_attr(attrs, "font-style") == Some("italic"),
            angle: svg_attr(attrs, "transform")
                .and_then(parse_rotate)
                .unwrap_or(0.0),
        });
    }
    out
}

/// The value of `name="…"` among a tag's attributes (`attrs`: what is
/// between the tag name and its `>`).
fn svg_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(found) = attrs[from..].find(name) {
        let at = from + found;
        let starts_a_name = at == 0 || attrs.as_bytes()[at - 1] == b' ';
        let tail = &attrs[at + name.len()..];
        if starts_a_name && tail.starts_with("=\"") {
            let value = &tail[2..];
            return value.find('"').map(|end| &value[..end]);
        }
        from = at + name.len();
    }
    None
}

/// The angle of `rotate(<deg> …)`.
fn parse_rotate(transform: &str) -> Option<f32> {
    let inner = transform.trim().strip_prefix("rotate(")?;
    let first = inner.split([' ', ',', ')']).next()?;
    first.trim().parse::<f32>().ok().filter(|a| a.is_finite())
}

/// XML text / attribute escapes undone (`&amp;` last, so `&amp;lt;` stays
/// the literal `&lt;`).
fn xml_unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The labels a view of `width x height` px at `viewport` shows for
/// `candidates` (`(x, y, label)` in the grid's pixel space), as DOM: one
/// placement from scratch, the anchors' world points taken from their pixels.
/// The render places through the cache's [`labels::LabelPlacement`], which
/// remembers its frames.
#[cfg(test)]
fn map_label_doms<L: core::borrow::Borrow<TileLabel>>(
    candidates: Vec<(f32, f32, L)>,
    width: f32,
    height: f32,
    viewport: &MapViewport,
    margin: f32,
) -> Vec<Dom> {
    let view = labels::LabelView {
        width,
        height,
        margin,
        zoom: viewport.zoom,
        centre: (0.5, 0.5),
    };
    let world_px = view.world_px();
    let offered: Vec<labels::LabelCandidate<'_>> = candidates
        .iter()
        .map(|(x, y, label)| labels::LabelCandidate {
            x: *x,
            y: *y,
            label: label_of(label),
            world: (
                0.5 + (f64::from(*x) - f64::from(width) * 0.5) / world_px,
                0.5 + (f64::from(*y) - f64::from(height) * 0.5) / world_px,
            ),
        })
        .collect();
    let frame = labels::LabelPlacement::new().place(&offered, &view, 0.0);
    frame
        .placed
        .iter()
        .filter_map(|p| match p.from {
            labels::PlacedFrom::Candidate(i) => {
                Some(label_dom(p.x, p.y, offered[i].label, viewport, 1.0))
            }
            labels::PlacedFrom::Remembered(_) => None,
        })
        .collect()
}

/// A candidate's label, held or borrowed.
#[cfg(test)]
fn label_of<L: core::borrow::Borrow<TileLabel>>(label: &L) -> &TileLabel {
    <L as core::borrow::Borrow<TileLabel>>::borrow(label)
}

/// One label's node: its text centred on `(x, y)` (grid pixels), in its
/// ink with its halo, turned along its road - or upright under the camera's
/// bearing (the grid turns by it, each point label turns back).
fn label_dom(x: f32, y: f32, label: &TileLabel, viewport: &MapViewport, opacity: f32) -> Dom {
    let (w, h) = labels::label_box(label);
    let turn = if label.angle.abs() > 0.01 {
        label.angle
    } else {
        -normalize_bearing(viewport.bearing_deg)
    };
    let transform = if turn.abs() > 0.01 {
        format!(" transform: rotate({turn:.2}deg);")
    } else {
        String::new()
    };
    // A label fading in or out; a placed one is fully drawn.
    let fade = if opacity < 0.999 {
        format!(" opacity: {:.3};", opacity.clamp(0.0, 1.0))
    } else {
        String::new()
    };
    let style = format!(
        "position: absolute; left: {:.1}px; top: {:.1}px; width: {:.1}px; height: {:.1}px; \
         margin: 0px; font-size: {:.1}px; line-height: {:.1}px; color: {}; text-align: \
         center; white-space: nowrap; text-shadow: 0px 0px 2px {};{}{}{}",
        x - w * 0.5,
        y - h * 0.5,
        w,
        h,
        label.size,
        h,
        label.fill,
        label.halo,
        if label.italic { " font-style: italic;" } else { "" },
        transform,
        fade,
    );
    crate::widgets::widget_p_with_text(AzString::from(label.text.as_str()))
        .with_css(style.as_str())
        // Part of the one "Map" graphic, like the tiles under it.
        .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
            role: azul_core::a11y::AccessibilityRole::Nothing,
            ..Default::default()
        })
}

// ────────── Drawn tiles — made on the worker, placed by the render ─────────

/// The size a tile's geometry is rasterised at: TWICE its 256 px logical
/// size. The image is laid out at 100% of the tile, so on a 2x display the
/// tile covers 512 device pixels - rasterising at 256 and letting the blit
/// stretch it made every map visibly soft. 2x is pixel-exact there, and on a
/// 1x display the blit AREA-AVERAGES on the way down, so the extra samples
/// come back as antialiasing rather than waste.
#[cfg_attr(not(all(feature = "xml", feature = "cpurender")), allow(dead_code))]
const TILE_RASTER_PX: u32 = 512;

/// The most labels one tile hands the render, its most important first. The
/// decoder emits up to 160 per tile (a street-level tile carries hundreds of
/// POIs and house numbers), and every one was a candidate the render sorted
/// and collision-tested on every frame - for a view that shows a few dozen
/// per tile at most.
pub const MAX_LABELS_PER_TILE: usize = 48;

/// The most drawn tiles the cache keeps: each holds a [`TILE_RASTER_PX`]
/// square RGBA image, 1 MB. A view needs 20 to 30 (the visible tiles and
/// their padding), a zoom keeps the previous level's as a stand-in. The
/// tiles' bytes stay cached (`tile_bytes`), so an evicted drawing that is
/// needed again is redrawn on the worker, without a download.
pub const MAX_DRAWN_TILES: usize = 64;

/// A tile as the render draws it: its geometry rasterised ONCE and its
/// labels parsed ONCE, both on the worker thread that decoded it
/// ([`draw_tile_svg`]). The render only places it: one image node and the
/// labels - no SVG parsing, no rasterising.
///
/// The render used to do both for every visible tile on EVERY render, on the
/// UI thread: each pan frame parsed and rasterised ~20 tile SVGs at 512 x
/// 512 (the 584 ms frame when the first tiles arrived), and every frame's
/// fresh image was a new texture to upload.
///
/// Cheap to clone: the image is shared (the same `ImageRef` id, so the
/// renderer keeps its texture), the labels sit behind an `Arc`.
#[derive(Debug, Clone)]
pub struct DrawnTile {
    /// The geometry, rasterised. `None` when this build cannot rasterise
    /// (then `geometry_svg`) or the SVG was unreadable (the render shows the
    /// tile's placeholder).
    pub image: Option<ImageRef>,
    /// The geometry as SVG, ONLY in a build without the CPU rasteriser,
    /// whose render draws it through the DOM's SVG path. Empty otherwise.
    pub geometry_svg: AzString,
    /// The labels, most important first, at most [`MAX_LABELS_PER_TILE`].
    pub labels: Arc<Vec<TileLabel>>,
}

/// Whether this build draws a tile's geometry through the DOM's SVG path
/// (no CPU rasteriser) instead of as an image.
const TILE_GEOMETRY_THROUGH_DOM: bool = cfg!(all(feature = "xml", not(feature = "cpurender")));

/// Draws a decoded tile's SVG (the decoder's `features_to_svg` output): cuts
/// the labels out ([`split_tile_svg`]), keeps the [`MAX_LABELS_PER_TILE`]
/// most important, rasterises the geometry.
///
/// The tile worker (`azul_dll`'s `tile_fetch_worker`) calls this after the
/// decode, so it runs on the worker thread. The render calls it only for a
/// tile whose fetcher handed back nothing but the SVG - once, and the result
/// is kept like any other drawing.
#[must_use]
pub fn draw_tile_svg(svg: &str) -> DrawnTile {
    let (geometry, mut labels) = split_tile_svg(svg);
    // Stable: labels of equal priority keep the decoder's order.
    labels.sort_by_key(|l| l.priority);
    labels.truncate(MAX_LABELS_PER_TILE);
    let image = rasterize_tile_geometry(&geometry);
    let geometry_svg = if TILE_GEOMETRY_THROUGH_DOM {
        AzString::from(geometry.into_owned())
    } else {
        // An unreadable tile keeps nothing a render would try again.
        AzString::from_const_str("")
    };
    DrawnTile {
        image,
        geometry_svg,
        labels: Arc::new(labels),
    }
}

/// The tile's geometry as an image, with the framework's SVG rasteriser (the
/// one that renders the tiger), which honours the `fill` / `stroke` the
/// decoder writes. (The DOM's SVG path only makes clip masks out of paths,
/// so it cannot paint the features' colours - the tiles rendered grey.)
#[cfg(all(feature = "xml", feature = "cpurender"))]
fn rasterize_tile_geometry(svg: &str) -> Option<ImageRef> {
    crate::cpurender::render_svg_to_imageref(svg.as_bytes(), TILE_RASTER_PX, TILE_RASTER_PX).ok()
}

#[cfg(not(all(feature = "xml", feature = "cpurender")))]
fn rasterize_tile_geometry(_svg: &str) -> Option<ImageRef> {
    None
}

/// What the render puts in a tile's box for its drawing: the image, else the
/// geometry through the DOM (a build without the rasteriser), else the
/// tile's "nothing to draw" mark.
fn drawn_tile_dom(drawn: &DrawnTile, z: u8, x: i32, y: i32, opacity: f32) -> Dom {
    if let Some(image) = &drawn.image {
        let css = if opacity < 0.999 {
            alloc::format!(
                "position: absolute; left: 0; top: 0; width: 100%; height: 100%; opacity: {:.3};",
                opacity.clamp(0.0, 1.0)
            )
        } else {
            String::from("position: absolute; left: 0; top: 0; width: 100%; height: 100%;")
        };
        return Dom::create_image(image.clone())
            .with_css(css.as_str())
            // One piece of the map graphic, which the tile grid names:
            // decorative, so a screen reader does not read out every tile.
            .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                role: azul_core::a11y::AccessibilityRole::Nothing,
                ..Default::default()
            });
    }
    if !drawn.geometry_svg.as_str().is_empty() {
        if let Some(dom) = svg_string_to_dom(drawn.geometry_svg.as_str()) {
            return dom;
        }
    }
    crate::widgets::widget_p_with_text(alloc::format!("✓? z{z}/{x}/{y}"))
        .with_css("position: absolute; left: 4px; top: 4px; font-size: 11px; color: #888;")
}

/// A drawing standing in for a missing tile: its image at `left`, `top`
/// (px, relative to the tile's box, which clips it) and `width x height` px.
/// `None` for a drawing without an image (a build without the rasteriser
/// draws only a tile's own geometry, through the DOM).
fn stand_in_dom(
    drawn: &DrawnTile,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    opacity: f32,
) -> Option<Dom> {
    let image = drawn.image.as_ref()?;
    let fade = if opacity < 0.999 {
        alloc::format!(" opacity: {:.3};", opacity.clamp(0.0, 1.0))
    } else {
        String::new()
    };
    let css = alloc::format!(
        "position: absolute; left: {left}px; top: {top}px; width: {width}px; height: \
         {height}px;{fade}"
    );
    Some(
        Dom::create_image(image.clone())
            .with_css(css.as_str())
            // Part of the one "Map" graphic, like the tile it stands in for.
            .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                role: azul_core::a11y::AccessibilityRole::Nothing,
                ..Default::default()
            }),
    )
}

/// The labels a missing tile's box shows from what stands in for it, in the
/// box's own units (`0..1` across), with the tile each came from. A finer
/// tile's labels all lie in its quarter; a coarser tile's are taken where
/// they fall inside the box and no finer tile covers that quarter, so no
/// name is offered twice.
fn stand_in_labels(pieces: &[(TilePiece, DrawnTile)]) -> Vec<((f64, f64), &TileLabel, MapTileId)> {
    let quarter = |u: f64, v: f64| (usize::from(u >= 0.5), usize::from(v >= 0.5));
    let mut covered = [[false; 2]; 2];
    for (piece, _) in pieces {
        if piece.size <= 0.5 {
            let (i, j) = quarter(piece.left, piece.top);
            covered[i][j] = true;
        }
    }
    let mut out = Vec::new();
    for (piece, drawn) in pieces {
        for label in drawn.labels.iter() {
            let u = piece.left + f64::from(label.x) / 256.0 * piece.size;
            let v = piece.top + f64::from(label.y) / 256.0 * piece.size;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let (i, j) = quarter(u, v);
            if piece.size > 0.5 && covered[i][j] {
                continue;
            }
            out.push(((u, v), label, piece.key.tile));
        }
    }
    out
}

/// Parse a standalone `<svg>…</svg>` string into a `Dom` subtree via
/// the framework's existing XML→DOM path.
///
/// The SVG is wrapped in a
/// minimal `<html><body>` envelope because `str_to_dom_unstyled`
/// expects a document root; the wrapper divs are zero-impact in
/// layout. Returns `None` if the `xml` feature is off or parsing
/// fails - the caller then falls back to the placeholder glyph.
// Render the decoded tile SVG to a COLOUR image node, reusing the framework's
// `render_svg_group` rasteriser (the one that renders the tiger), which honours
// the SVG `fill`/`stroke` attrs that `features_to_svg` emits. The DOM SVG path
// (`str_to_dom_unstyled` → `SvgNodeData::Path`) only produces a clip mask, so it
// cannot paint the feature colours — hence the tiles rendered grey.
#[cfg(all(feature = "xml", feature = "cpurender"))]
#[must_use]
pub fn svg_string_to_dom(svg: &str) -> Option<Dom> {
    // At TILE_RASTER_PX, twice the tile's logical size (see there). The tile
    // grid no longer comes here: its tiles are drawn on the worker
    // (`draw_tile_svg`) and only placed by the render.
    let img = rasterize_tile_geometry(svg)?;
    Some(
        Dom::create_image(img)
            .with_css("position: absolute; left: 0; top: 0; width: 100%; height: 100%;")
            // One piece of the map graphic, which the tile grid names: decorative,
            // so a screen reader does not read out every tile.
            .with_accessibility_info(azul_core::a11y::AccessibilityInfo {
                role: azul_core::a11y::AccessibilityRole::Nothing,
                ..Default::default()
            }),
    )
}

#[cfg(all(feature = "xml", not(feature = "cpurender")))]
pub fn svg_string_to_dom(svg: &str) -> Option<Dom> {
    use azul_core::xml::{str_to_dom_unstyled_loading_fonts, ComponentMap};

    let wrapped = alloc::format!("<html><body>{}</body></html>", svg);
    let nodes = crate::xml::parse_xml_string(&wrapped).ok()?;
    let component_map = ComponentMap::default();
    str_to_dom_unstyled_loading_fonts(nodes.as_ref(), &component_map, crate::xml::FONT_SOURCE)
        .ok()
}

#[cfg(not(feature = "xml"))]
fn svg_string_to_dom(_svg: &str) -> Option<Dom> {
    // A tile/page SVG arrived and this build cannot turn it into a DOM — the
    // caller sees a permanent None, indistinguishable from a bad SVG.
    static ANNOUNCE: std::sync::Once = std::sync::Once::new();
    ANNOUNCE.call_once(|| {
        eprintln!(
            "[azul][svg] svg_string_to_dom called, but this build has no `xml` feature — \
             SVG-to-DOM always returns None. Rebuild azul-layout with the `xml` feature"
        );
    });
    None
}

/// Fires once when the widget first mounts. Kicks the initial tile
/// fetches so the map populates without waiting for a user gesture.
/// (The `VirtualView` marks the viewport's tiles `Pending` during the
/// layout pass that precedes mount-event dispatch; this handler then
/// spawns the workers for them.) Returns `RefreshDom` so the
/// `Fetching` state shows immediately.
extern "C" fn map_on_after_mount(mut data: RefAny, mut info: CallbackInfo) -> Update {
    #[cfg(feature = "std")]
    if widget_settings(&info).map_debug {
        eprintln!("[map] after_mount fired");
    }
    mount_map(&mut data, &info);
    spawn_pending_tile_fetches(&mut data, &mut info);
    // Install a low-frequency sweep timer. Pointer/scroll/after_mount spawn
    // fetches directly, but a viewport change that originates from a *rebuild*
    // (an app's zoom/recentre button → with_viewport) marks new tiles `Pending`
    // in the VirtualView render, which has no `add_thread` — so without this
    // sweep the map would sit grey after a button-zoom until the next
    // drag/wheel. The timer's cache clone tracks the persistent dataset
    // `transfer_states` keeps across rebuilds, so it stays unified.
    let sweep = Timer::create(
        data.clone(),
        TimerCallback::create(map_fetch_sweep_tick),
        info.get_system_time_fn(),
    )
    .with_interval(Duration::System(SystemTimeDiff::from_millis(250)));
    info.add_timer(TimerId::unique(), sweep);
    // Re-render the VirtualView IN PLACE (not RefreshDom). RefreshDom would
    // rebuild the DOM, allocate a fresh MapTileCache, and orphan the clone of
    // the cache we just handed the worker threads — their tiles would then write
    // to a cache nobody renders. The dataset is shared via the construction-time
    // RefAny::clone(), so re-invoking in place lets the workers' writes land in
    // the same cache the VirtualView reads.
    rerender_map_view(&mut data, &mut info);
    Update::DoNothing
}

/// Scan the cache for `Pending` tiles and spawn one framework `Thread`
/// per tile (capped per call so a big viewport jump doesn't spawn
/// hundreds at once). Each thread gets:
/// - init `RefAny` = `TileFetchInit { tile, url }`
/// - writeback `RefAny` = a clone of the cache dataset, so `map_tile_writeback` mutates the same
///   cache the `VirtualView` reads.
///
/// Tiles transition `Pending → Fetching` here so they aren't
/// re-spawned next frame. No-op when the cache has no `fetch_callback`.
fn spawn_pending_tile_fetches(data: &mut RefAny, info: &mut CallbackInfo) {
    use azul_core::task::ThreadId;

    use crate::thread::Thread;

    let widgets = widget_settings(info);
    let debug = widgets.map_debug;

    // Collect the work first (URL build + state flip) under one borrow,
    // then spawn outside it so we don't hold the cache lock across
    // `info.add_thread`.
    let mut to_spawn: Vec<TileFetchInit> = Vec::new();
    {
        let Some(mut cache) = data.downcast_mut::<MapTileCache>() else {
            // The dataset handed to this callback is not a MapTileCache. Every
            // tile stays Pending forever and the map shows placeholders — the
            // exact symptom of "panning works, tiles never paint".
            #[cfg(feature = "std")]
            if debug {
                std::eprintln!("[map] spawn_pending: ABORT — dataset is not a MapTileCache");
            }
            return;
        };
        if cache.fetch_callback.is_none() {
            // No worker wired. Either the build has no `map-tiles` feature, or
            // the callback was lost when the cache RefAny was rebuilt (the
            // merge callback is what preserves it across relayout).
            #[cfg(feature = "std")]
            if debug {
                std::eprintln!(
                    "[map] spawn_pending: ABORT — no fetch_callback on the cache ({} tiles held)",
                    cache.tiles.len()
                );
            }
            return; // no worker wired — leave tiles Pending (placeholder grid)
        }
        // The look the last render resolved from the window's mode. Reading
        // the desktop's mode here instead flipped an app pinned dark on a
        // light desktop back to light four times a second.
        let look = cache.current_look();
        let look_changed = cache.set_active_look(look);
        #[cfg(feature = "std")]
        if debug {
            std::eprintln!(
                "[map] spawn_pending: scheme={:?} look={:?} \
                 look_changed={look_changed} ready={} pending={}",
                cache.cascade_scheme,
                look,
                cache
                    .tiles
                    .values()
                    .filter(|e| matches!(e, TileEntry::Ready { .. }))
                    .count(),
                cache
                    .tiles
                    .values()
                    .filter(|e| matches!(e, TileEntry::Pending))
                    .count(),
            );
        }
        // A tile that is merely QUEUED for a look we have since left is RE-KEYED
        // to the look we now want — not dropped, and never fetched for the look
        // nobody is going to look at. `Pending` means "wanted, nothing done
        // yet"; what is wanted has not changed, only which sheet to style it
        // with, so moving the key preserves the request and costs no request.
        //
        // Dropping them instead would strand the queue of the render before a
        // mode switch: the whole viewport would have to be re-queued by the
        // next render before anything could be fetched.
        //
        // `Fetching` / `Ready` / `Failed` are never touched here: those hold real
        // work, and each is already filed under the look it belongs to.
        let stale: Vec<TileStyleKey> = cache
            .tiles
            .iter()
            .filter(|(k, e)| matches!(e, TileEntry::Pending) && k.look != look)
            .map(|(k, _)| *k)
            .collect();
        for k in stale {
            cache.tiles.remove(&k);
            cache
                .tiles
                .entry(TileStyleKey { tile: k.tile, look })
                .or_insert(TileEntry::Pending);
        }
        cache.drop_unwanted_pending();
        // The view's tiles again: a failure old enough is queued once more
        // (the network may be back) without waiting for a pan.
        if let Some(wanted) = cache.wanted {
            cache.want_tiles_at(wanted, look, map_clock());
        }
        // The shipped tiles at the look shown: queued whatever the view
        // wants, since they stand in for every tile that has not arrived.
        let pinned: Vec<MapTileId> = cache.pinned.iter().copied().collect();
        for tile in &pinned {
            cache
                .tiles
                .entry(TileStyleKey { tile: *tile, look })
                .or_insert(TileEntry::Pending);
        }

        let budget = spawn_budget(&cache);
        // The shipped tiles first (a restyle each, no network), then
        // centre-out: the tiles under the user's eyes first, the off-screen
        // margin and other-zoom leftovers last (see `pending_tiles_nearest_first`).
        let mut queue = cache.pending_tiles_nearest_first();
        queue.sort_by_key(|key| !cache.pinned.contains(&key.tile));
        let pending: Vec<TileStyleKey> = queue.into_iter().take(budget).collect();
        let language = info.get_layout_window().active_language().id;
        for key in pending {
            to_spawn.push(TileFetchInit {
                debug,
                stats: widgets.map_stats,
                ..tile_fetch_init(&cache, key, &language)
            });
            cache.tiles.insert(key, TileEntry::Fetching);
        }
        // Now that the current view's tiles are queued (Fetching, so eviction
        // protects them), bound the cache by dropping tiles far from the
        // viewport — otherwise panning/zooming grows it without limit.
        cache.prune_distant_tiles();
    }

    let (cb, pool) = {
        let Some(cache) = data.downcast_ref::<MapTileCache>() else {
            #[cfg(feature = "std")]
            if debug {
                std::eprintln!("[map] spawn_pending: ABORT — dataset vanished before spawn");
            }
            return;
        };
        let Some(cb) = cache.fetch_callback.as_ref() else {
            #[cfg(feature = "std")]
            if debug {
                std::eprintln!("[map] spawn_pending: ABORT — fetch_callback gone at spawn");
            }
            return;
        };
        (cb.clone(), cache.setup.thread_pool.clone())
    };

    #[cfg(feature = "std")]
    let spawn_count = to_spawn.len();
    // Distinguish "nothing to do" from "never got here" — a quiet log and an
    // aborted one look identical otherwise.
    #[cfg(feature = "std")]
    if spawn_count == 0 && debug {
        std::eprintln!("[map] spawn_pending: 0 tiles were Pending (nothing to spawn)");
    }
    for init in to_spawn {
        let init_data = RefAny::new(init);
        let writeback_data = data.clone(); // same cache dataset
        let thread = match &pool {
            OptionThreadPool::Some(pool) => {
                pool.create_thread(init_data, writeback_data, cb.clone())
            }
            OptionThreadPool::None => Thread::create(init_data, writeback_data, cb.clone()),
        };
        info.add_thread(ThreadId::unique(), thread);
    }
    #[cfg(feature = "std")]
    if debug {
        eprintln!("[map] spawn_pending: {spawn_count} thread(s) spawned");
    }
}

/// The job that fetches (or restyles) the tile `key` names for `cache`'s map.
///
/// Each job is styled for the look ITS KEY asks for, not for one cache-wide
/// "current" look: a pass can carry jobs for two looks at once (the new one
/// being filled in, an old one still queued) and neither invalidates the
/// other. Bytes already in hand make it a restyle with no network at all:
/// a tile's geometry is downloaded once per session. Otherwise the worker
/// looks in the map's disk cache first.
fn tile_fetch_init(cache: &MapTileCache, key: TileStyleKey, language: &AzString) -> TileFetchInit {
    TileFetchInit {
        tile: key.tile,
        url: AzString::from(build_tile_url(cache.layer.url_template.as_str(), key.tile)),
        style_css: cache.layer.effective_style_css_for(key.look),
        look: key.look,
        bytes: cache
            .tile_bytes
            .get(&key.tile)
            .cloned()
            .unwrap_or_else(|| azul_css::U8Vec::from_vec(Vec::new())),
        client: cache.setup.http_client.clone(),
        cache_dir: cache.setup.disk_cache_dir.clone(),
        cache_max_bytes: cache.setup.disk_cache_max_bytes,
        disk_usage: Arc::clone(&cache.disk_usage),
        language: language.clone(),
        // The caller, which has a window to ask, sets the two switches
        // ([`spawn_pending_tile_fetches`]).
        debug: false,
        stats: false,
    }
}

/// How many new fetches one pass may start: the room left under the setup's
/// `max_in_flight`, or [`MAX_SPAWN_PER_CALL`] when there is no limit.
fn spawn_budget(cache: &MapTileCache) -> usize {
    match cache.setup.max_in_flight {
        0 => MAX_SPAWN_PER_CALL,
        cap => {
            let in_flight = cache
                .tiles
                .values()
                .filter(|e| matches!(e, TileEntry::Fetching))
                .count();
            (cap as usize).saturating_sub(in_flight)
        }
    }
}

/// Fetches one pass starts when the map has no `max_in_flight` — bounds the
/// burst on a big viewport jump, but not how many are running.
const MAX_SPAWN_PER_CALL: usize = 16;

/// Low-frequency timer that spawns fetches for any `Pending` tiles the
/// `VirtualView` marked since the last spawn - the path that the
/// `pointer/scroll/after_mount` handlers can't cover (a rebuild-driven viewport
/// change marks tiles `Pending` in the `VirtualView` render, which has no
/// `add_thread`). Installed once in `map_on_after_mount`. The `data` clone
/// tracks the persistent dataset, so writebacks land in the rendered cache.
/// Cheap no-op when nothing is `Pending`; never `RefreshDom`s (that would
/// orphan the cache the workers write to - tile writebacks drive re-render).
extern "C" fn map_fetch_sweep_tick(
    mut data: RefAny,
    mut info: TimerCallbackInfo,
) -> TimerCallbackReturn {
    spawn_pending_tile_fetches(&mut data, &mut info.callback_info);
    TimerCallbackReturn {
        should_update: Update::DoNothing,
        should_terminate: TerminateTimer::Continue,
    }
}

/// `{z}/{x}/{y}` substitution. Mirrors `azul_dll`'s `build_tile_url`
/// (the widget can't reach the dll, so it's duplicated here - trivial).
fn build_tile_url(template: &str, tile: MapTileId) -> String {
    use alloc::string::ToString;
    template
        .replace("{z}", &tile.z.to_string())
        .replace("{x}", &tile.x.to_string())
        .replace("{y}", &tile.y.to_string())
}

#[must_use]
/// Worker-thread → main-thread writeback.
///
/// `cache_dataset` is the
/// `writeback_data` handed to `Thread::create` (the same
/// `MapTileCache` the widget reads); `incoming` is the `TileReadyMsg`
/// the worker sent. Files the tile's drawing (or its SVG, or the failure)
/// and re-renders THIS map's `VirtualView` in place - one tile's arrival is
/// one re-render of the map's own view, never a DOM rebuild, and the
/// arrivals of one frame share it (the re-render queue is per view).
pub extern "C" fn map_tile_writeback(
    mut cache_dataset: RefAny,
    mut incoming: RefAny,
    mut info: CallbackInfo,
) -> Update {
    let widgets = widget_settings(&info);
    // The worker sent something that is not a TileReadyMsg: the tile arrived
    // and is dropped on the floor here.
    let Some(mut m) = incoming.downcast_mut::<TileReadyMsg>() else {
        #[cfg(feature = "std")]
        if widgets.map_debug {
            std::eprintln!("[map] writeback: DROPPED — payload is not a TileReadyMsg");
        }
        return Update::DoNothing;
    };
    // TAKE the payload: the message is this writeback's alone. Cloning it
    // copied the tile's MVT bytes and SVG on the UI thread for nothing.
    let drawn = m.drawn.take();
    let msg = (
        m.tile,
        core::mem::replace(&mut m.svg, AzString::from_const_str("")),
        m.error.clone(),
        m.look,
        core::mem::replace(&mut m.bytes, azul_css::U8Vec::from_vec(Vec::new())),
    );
    drop(m);
    {
        let Some(mut cache) = cache_dataset.downcast_mut::<MapTileCache>() else {
            // The tile came back but the dataset it targets is no longer a
            // MapTileCache — typically a rebuild replaced it. The fetch
            // succeeded and the pixels are still discarded.
            #[cfg(feature = "std")]
            if widgets.map_debug {
                std::eprintln!(
                    "[map] writeback: DROPPED tile=({},{},{}) — target dataset is not a \
                     MapTileCache",
                    msg.0.z,
                    msg.0.x,
                    msg.0.y
                );
            }
            return Update::DoNothing;
        };
        // Cache the geometry FIRST and unconditionally. Whatever happens to the
        // styled result, these bytes mean this tile never has to be downloaded
        // again — including for a look nobody has asked for yet.
        let fetched_bytes = msg.4.as_ref().len();
        if fetched_bytes != 0 {
            cache.tile_bytes.insert(msg.0, msg.4);
        }

        // File the result under the look it was STYLED FOR. There is no
        // "arrived for the wrong theme" case any more: a result for a look the
        // widget has moved on from is still correct data for that look, so it is
        // kept, not thrown away and re-fetched. If the user flips back it paints
        // instantly; until then it serves as the fallback for its own tile.
        let key = TileStyleKey {
            tile: msg.0,
            look: msg.3,
        };
        let ok = msg.2.as_str().is_empty();
        let svg_len = msg.1.as_str().len();
        let was_drawn = drawn.is_some();
        match (ok, drawn) {
            // The built-in worker: drawn on its thread, the render places it.
            (true, Some(drawn)) => cache.mark_tile_drawn(key, drawn),
            // A fetcher that hands back only the SVG: the render draws it once.
            (true, None) => cache.mark_tile_ready(key, msg.1),
            (false, _) => cache.mark_tile_failed(key, msg.2.clone()),
        }

        // Logged AFTER the decision, reporting the decision. The old line
        // printed `ok=true` from "the error string is empty" BEFORE the theme
        // check that then discarded the tile — so a tile about to be thrown
        // away and re-fetched logged as a success. A log line that lies is
        // worse than no log line.
        #[cfg(feature = "std")]
        if widgets.map_debug {
            eprintln!(
                "[map] writeback tile=({},{},{}) theme={:?} stored={} drawn={} svg_len={} \
                 bytes_cached={} err={:?}",
                msg.0.z,
                msg.0.x,
                msg.0.y,
                msg.3,
                if ok { "Ready" } else { "Failed" },
                was_drawn,
                svg_len,
                fetched_bytes,
                msg.2.as_str()
            );
        }
        if widgets.map_stats {
            print_tile_stats(&cache);
        }
    } // drop the cache borrow before touching `info`

    // Re-render the map's VirtualView IN PLACE so the pure content callback
    // re-reads the shared cache we just mutated. NOT `RefreshDom`: a DOM rebuild
    // would allocate a fresh `MapTileCache` and orphan THIS worker's clone of it
    // (the VirtualView's `refany`, the node dataset and the worker's writeback
    // handle are all clones of one `RefAny` — same underlying data — only while
    // the DOM is not rebuilt). Re-invoking in place keeps that share intact, so
    // this tile and every later one reach the rendered view.
    rerender_map_view(&mut cache_dataset, &mut info);
    Update::DoNothing
}

/// Re-render THIS map's `VirtualView` - the node carrying the cache's
/// `view_marker` - and nothing else in the window: a tile that arrives or a
/// pan used to re-render every view (an icon swap view, a terminal, a video
/// next to the map). Every view only while the marker is not found (the map
/// is not laid out yet).
fn rerender_map_view(data: &mut RefAny, info: &mut CallbackInfo) {
    let marker = data
        .downcast_ref::<MapTileCache>()
        .map(|cache| cache.view_marker.clone());
    rerender_marked_view(marker, info);
    keep_fading(data, info);
}

/// The map's clock: seconds since a map first asked. What the fades of
/// labels and tiles start and end at.
fn map_clock() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs_f64()
}

/// How often a fade in flight draws the view again, ms: about a frame.
const FADE_FRAME_MS: u64 = 16;

/// Ticks without a fade in flight after which the fade timer stops.
const FADE_IDLE_TICKS: u32 = 6;

/// Makes sure the view is drawn again while a fade runs: starts the fade
/// timer unless it runs. Every callback that re-renders the view calls this,
/// because the render that starts a fade cannot start a timer itself and
/// runs only after the callback; the timer stops itself when there is
/// nothing to fade.
fn keep_fading(data: &mut RefAny, info: &mut CallbackInfo) {
    let start = match data.downcast_mut::<MapTileCache>() {
        Some(mut cache) if !cache.fade_timer_running => {
            cache.fade_timer_running = true;
            cache.fade_idle_ticks = 0;
            true
        }
        _ => false,
    };
    if start {
        let timer = Timer::create(
            data.clone(),
            TimerCallback::create(map_fade_tick),
            info.get_system_time_fn(),
        )
        .with_interval(Duration::System(SystemTimeDiff::from_millis(FADE_FRAME_MS)));
        info.add_timer(TimerId::unique(), timer);
    }
}

/// The fade timer: draws the view while a fade is in flight (and once more
/// after it ends, so its last frame is drawn at full), and stops after
/// [`FADE_IDLE_TICKS`] ticks without one.
extern "C" fn map_fade_tick(mut data: RefAny, mut info: TimerCallbackInfo) -> TimerCallbackReturn {
    #[allow(clippy::cast_precision_loss)] // a few milliseconds
    let last_frame = FADE_FRAME_MS as f64 / 1000.0;
    let now = map_clock();
    let redraw = match data.downcast_mut::<MapTileCache>() {
        None => false,
        Some(mut cache) => {
            if now <= cache.fade_until + last_frame {
                cache.fade_idle_ticks = 0;
                true
            } else {
                cache.fade_idle_ticks += 1;
                if cache.fade_idle_ticks > FADE_IDLE_TICKS {
                    cache.fade_timer_running = false;
                    return TimerCallbackReturn {
                        should_update: Update::DoNothing,
                        should_terminate: TerminateTimer::Terminate,
                    };
                }
                false
            }
        }
    };
    if redraw {
        let marker = data
            .downcast_ref::<MapTileCache>()
            .map(|cache| cache.view_marker.clone());
        rerender_marked_view(marker, &mut info.callback_info);
    }
    TimerCallbackReturn {
        should_update: Update::DoNothing,
        should_terminate: TerminateTimer::Continue,
    }
}

/// Where a tile's label stands in the world (Web Mercator fractions, `0..1`
/// west to east and north to south).
fn label_world(tile: MapTileId, label: &TileLabel) -> (f64, f64) {
    let count = f64::from(1u32 << u32::from(tile.z.min(31)));
    (
        (f64::from(tile.x) + f64::from(label.x) / 256.0) / count,
        (f64::from(tile.y) + f64::from(label.y) / 256.0) / count,
    )
}

/// [`rerender_map_view`] for a marker already read out of the cache (the
/// handlers that hold its borrow until they fire the user's hook).
fn rerender_marked_view(marker: Option<AzString>, info: &mut CallbackInfo) {
    let view = marker
        .filter(|m| !m.as_str().is_empty())
        .and_then(|m| info.get_node_id_by_marker(m))
        .and_then(|node| node.node.into_crate_internal().map(|id| (node.dom, id)));
    match view {
        Some((dom, node)) => info.trigger_virtual_view_rerender(dom, node),
        None => info.trigger_all_virtual_view_rerender(),
    }
}

/// What the window `info` belongs to asks of the widgets (`AZ_MAP_DEBUG`, `AZ_MAP_STATS`,
/// `AZ_VIDEO_FRAMELOG`): a callback that has the window reads them from it; the render callback
/// and the workers, which have none, read the copy the map took on mount
/// ([`MapTileCache::debug`], [`TileFetchInit::debug`]).
const fn widget_settings(info: &CallbackInfo) -> crate::settings::widgets::WidgetSettings {
    info.get_layout_window().settings.widgets
}

/// The `AZ_MAP_TILES` line of the map's counters (`AZ_MAP_STATS=1`, which `AzMaps` sets for its
/// `--stats` switch; `WidgetSettings::map_stats`, read once at the app's start). The counters are
/// three lines on stdout:
///
/// - `AZ_MAP_TILES <ready> <pending> <fetching> <failed> <drawn>` after every
///   tile that arrives: the cache's entries by state, and the drawings held;
/// - `AZ_MAP_RENDER <micros> <tiles> <labels>` after every render of the tile
///   grid (the `VirtualView` callback, UI thread): how long it took and the
///   nodes it made;
/// - the worker's `AZ_MAP_TILE <z>/<x>/<y> <fetch_ms> <decode_ms> <draw_ms>
///   <bytes>` per tile (`azul_dll`'s `tile_fetch_worker`, [`TileFetchInit::stats`]).
///
/// The callbacks read the switch from their window, the render callback from
/// [`MapTileCache::stats`].
fn print_tile_stats(cache: &MapTileCache) {
    let (mut ready, mut pending, mut fetching, mut failed) = (0usize, 0usize, 0usize, 0usize);
    for entry in cache.tiles.values() {
        match entry {
            TileEntry::Ready { .. } => ready += 1,
            TileEntry::Pending => pending += 1,
            TileEntry::Fetching => fetching += 1,
            TileEntry::Failed { .. } => failed += 1,
        }
    }
    println!(
        "AZ_MAP_TILES {ready} {pending} {fetching} {failed} {}",
        cache.drawn.len()
    );
}

/// Inclusive `(x_min, x_max, y_min, y_max)` tile range for a `width_px x
/// height_px` viewport centred at tile-space `(centre_x, centre_y)`, at
/// fractional `zoom_scale` and integer `tile_count` (2^z). The pure core of
/// `map_widget_render`'s grid loop — what decides which tiles get fetched.
///
/// The range is the tiles that actually INTERSECT the viewport, plus ONE tile of
/// padding per axis (USER RULING 2026-09-14: "even with one tile padding over the
/// 4x3 visible tiles it's 5x4 = 20 tiles, not 42"). The padding goes on the side
/// whose viewport edge is nearest the next tile boundary — the tile a small pan
/// reveals first.
///
/// This used to add a whole tile on EVERY side (`+ 1.0` to each half-extent) and
/// then took `ceil` of an inclusive maximum, which names the tile that starts
/// beyond the edge. Together that made an 874x523 map request 42 tiles (7x6) for
/// 12 visible. Every request is a real download: ask for what is shown.
///
/// x is not clamped (the map wraps horizontally; callers take the column mod
/// `tile_count`); y is clamped to `0..=tile_count-1`, and padding that would fall
/// past a pole goes to the other side instead of being lost.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)] // bounded layout/render
                                                                       // numeric cast
fn visible_tile_range(
    centre_x: f32,
    centre_y: f32,
    width_px: f32,
    height_px: f32,
    zoom_scale: f32,
    tile_count: u32,
) -> (i32, i32, i32, i32) {
    let tile_px = 256.0 * zoom_scale;
    let half_w = (width_px / tile_px).abs() * 0.5;
    let half_h = (height_px / tile_px).abs() * 0.5;
    let max_idx = tile_count as i32 - 1;

    let (x_min, x_max) = padded_axis(centre_x, half_w, None);
    let (y_min, y_max) = padded_axis(centre_y, half_h, Some(max_idx));
    (x_min, x_max, y_min, y_max)
}

/// One axis of [`visible_tile_range`]: the tiles intersecting
/// `[centre - half, centre + half]`, plus one tile on the nearer side.
/// `clamp_max` bounds a clamped axis (y) to `0..=clamp_max`.
#[allow(clippy::cast_possible_truncation)] // saturating float->int casts, by design
fn padded_axis(centre: f32, half: f32, clamp_max: Option<i32>) -> (i32, i32) {
    let lo_edge = centre - half;
    let hi_edge = centre + half;
    // A non-finite extent (zoom scale 0 → infinite tiles per pixel) spans
    // everything, and a NaN centre collapses to one cell; the saturating casts
    // already say both. Neither is a real view, so neither gets padding.
    if !half.is_finite() || !centre.is_finite() {
        let (lo, hi) = (lo_edge.floor() as i32, hi_edge.ceil() as i32);
        return match clamp_max {
            Some(m) => (lo.max(0), hi.min(m)),
            None => (lo, hi),
        };
    }
    // Tile n covers [n, n + 1). The first tile the view touches is floor(lo);
    // the last is the tile whose START is below hi, i.e. ceil(hi) - 1 — and at
    // least the first, for a zero-width view.
    let mut lo = lo_edge.floor() as i32;
    let mut hi = (hi_edge.ceil() as i32).saturating_sub(1).max(lo);
    if let Some(m) = clamp_max {
        // A degenerate tile count (0, or u32::MAX wrapping to -1) leaves no valid
        // row: return an EMPTY span (lo > hi) so the caller's loop never runs.
        // `clamp` would panic on a max below its min.
        if m < 0 {
            return (0, m);
        }
        lo = lo.clamp(0, m);
        hi = hi.clamp(lo, m);
    }
    // One tile of padding, toward the edge nearest the next tile boundary.
    let lo_gap = lo_edge - lo_edge.floor(); // how close the tile before `lo` is
    let hi_gap = hi_edge.ceil() - hi_edge; // how close the tile after `hi` is
    let lo_room = clamp_max.is_none_or(|_| lo > 0);
    let hi_room = clamp_max.is_none_or(|m| hi < m);
    if (lo_gap <= hi_gap && lo_room) || !hi_room {
        if lo_room {
            lo = lo.saturating_sub(1);
        }
    } else {
        hi = hi.saturating_add(1);
    }
    (lo, hi)
}

/// Wrap a (possibly negative or over-range) tile column into the valid
/// `0..tile_count` band - the horizontal world-wrap. `rem_euclid` (not `%`)
/// so columns west of the antimeridian map to the east side: at `tile_count`
/// = 4, column `-1` → `3`, column `4` → `0`.
#[allow(clippy::cast_possible_wrap)] // bounded layout/render numeric cast
fn wrap_tile_x(x: i32, tile_count: u32) -> u32 {
    x.rem_euclid(tile_count.max(1) as i32) as u32
}

/// `f(view)` - the tile ids a `viewport` needs to fill a `bounds`-sized widget.
/// Shared by the `VirtualView` render and the pan/zoom handlers so a handler can
/// mark + spawn the NEW viewport's tiles immediately, rather than waiting for the
/// next render pass to discover them. Mirrors `map_widget_render`'s grid math.
#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded layout/render numeric
                                                                   // cast
fn map_visible_tiles(
    viewport: &MapViewport,
    bounds: azul_core::geom::LogicalSize,
    layer: &MapTileLayer,
) -> Vec<MapTileId> {
    map_wanted_tiles(viewport, bounds, layer).tiles().collect()
}

/// The tile range a view of `bounds` at `viewport` needs: what the render
/// draws, including the tilt/rotation overscan and the one tile of padding.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded layout/render numeric cast
fn map_wanted_tiles(
    viewport: &MapViewport,
    bounds: azul_core::geom::LogicalSize,
    layer: &MapTileLayer,
) -> WantedTiles {
    let z_int = (viewport.zoom.floor() as i32)
        .clamp(i32::from(layer.min_zoom), i32::from(layer.max_zoom)) as u8;
    let tile_count = 1u32 << u32::from(z_int);
    let frac_zoom = viewport.zoom - f32::from(z_int);
    let zoom_scale = 2.0_f32.powf(frac_zoom);
    let centre_x = lon_to_tile_x(viewport.centre_lon_deg, f64::from(tile_count)) as f32;
    let centre_y = lat_to_tile_y(viewport.centre_lat_deg, f64::from(tile_count)) as f32;
    let (over_w, over_h) = camera_overscan(viewport, bounds.width, bounds.height);
    let (x_min, x_max, y_min, y_max) = visible_tile_range(
        centre_x,
        centre_y,
        bounds.width * over_w,
        bounds.height * over_h,
        zoom_scale,
        tile_count,
    );
    WantedTiles {
        z: z_int,
        x_min,
        x_max,
        y_min,
        y_max,
    }
}

/// A rectangle of tiles at one zoom level, as [`visible_tile_range`] returns
/// it: `x` is not yet wrapped around the antimeridian, `y` is clamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WantedTiles {
    pub z: u8,
    pub x_min: i32,
    pub x_max: i32,
    pub y_min: i32,
    pub y_max: i32,
}

impl WantedTiles {
    /// Every tile in the range, `x` wrapped into the world.
    #[allow(clippy::cast_sign_loss)] // y is clamped to 0.. by visible_tile_range
    pub fn tiles(self) -> impl Iterator<Item = MapTileId> {
        let tile_count = 1u32 << u32::from(self.z.min(31));
        (self.x_min..=self.x_max).flat_map(move |x| {
            (self.y_min..=self.y_max).map(move |y| MapTileId {
                z: self.z,
                x: wrap_tile_x(x, tile_count),
                y: y as u32,
            })
        })
    }

    /// Whether `tile` is one of [`tiles`](Self::tiles).
    #[must_use]
    pub fn contains(self, tile: MapTileId) -> bool {
        if tile.z != self.z {
            return false;
        }
        let y = i64::from(tile.y);
        if y < i64::from(self.y_min) || y > i64::from(self.y_max) {
            return false;
        }
        if self.x_max < self.x_min {
            return false;
        }
        let tile_count = 1_i64 << u32::from(self.z.min(31));
        let span = i64::from(self.x_max) - i64::from(self.x_min);
        if span + 1 >= tile_count {
            return true; // the range wraps the whole world
        }
        (i64::from(tile.x) - i64::from(self.x_min)).rem_euclid(tile_count) <= span
    }
}

/// What the map shows, for the accessibility value of the tile grid:
/// "48.21 N, 16.37 E, zoom 6.0".
fn map_viewport_description(viewport: &MapViewport) -> String {
    let lat = viewport.centre_lat_deg;
    let lon = viewport.centre_lon_deg;
    alloc::format!(
        "{:.2} {}, {:.2} {}, zoom {:.1}",
        lat.abs(),
        if lat < 0.0 { "S" } else { "N" },
        lon.abs(),
        if lon < 0.0 { "W" } else { "E" },
        viewport.zoom
    )
}

// ────────── VirtualView callback — visible-tile rendering ─────────────

#[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target +fma; keep explicit a*b+c
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)] // bounded layout/render numeric cast
#[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse routine
                                 // (one branch per case)
extern "C" fn map_widget_render(data: RefAny, info: VirtualViewCallbackInfo) -> VirtualViewReturn {
    // What one tile's box shows: its drawing (shared with the cache, cheap
    // to clone), or the glyph of its state.
    enum TileDisplay {
        Glyph(&'static str),
        /// The drawings the box shows, bottom first ([`MapTileCache::tile_stack`]);
        /// `own` when the last one is the tile's own.
        Stack {
            pieces: Vec<(TilePiece, DrawnTile)>,
            own: bool,
        },
    }
    let mut data = data;
    // The window's switches, as the map took them on mount (a render callback has no window to
    // ask).
    let (debug, stats) = data
        .downcast_ref::<MapTileCache>()
        .map_or((false, false), |cache| (cache.debug, cache.stats));
    let started = stats.then(std::time::Instant::now);
    let bounds = info.get_bounds();
    let bounds_logical = bounds.get_logical_size();
    let width_px = bounds_logical.width;
    let height_px = bounds_logical.height;

    // Defensive: if the widget was placed in a container that gives it no definite
    // size, the bounds come through as 0 or non-finite. Computing a tile grid then
    // positions tiles at NaN/∞ (off-screen → blank) and can allocate unboundedly, so
    // render nothing until the layout settles to a finite box.
    if !width_px.is_finite() || !height_px.is_finite() || width_px <= 0.0 || height_px <= 0.0 {
        if debug {
            eprintln!("[map] non-finite bounds {width_px}x{height_px} — skipping render");
        }
        return VirtualViewReturn {
            dom: OptionDom::None,
            materialized: azul_core::geom::LogicalRect::new(
                azul_core::geom::LogicalPosition::zero(),
                bounds_logical,
            ),
            virtual_rect: azul_core::geom::LogicalRect::new(
                azul_core::geom::LogicalPosition::zero(),
                bounds_logical,
            ),
        };
    }

    let (layer, viewport, look) = match data.downcast_mut::<MapTileCache>() {
        Some(mut c) => {
            // THE WINDOW OWNS LIGHT/DARK. The look is the layer's cartography
            // taken to the window's mode, resolved here, before the tile
            // lookup, and nowhere else. A mode switch renders the view again
            // (the engine re-invokes every view when the mode moves), and
            // resolving where the keys are read is what makes that render
            // re-key the tiles: a miss under the new look inserts Pending,
            // and the sweep styles it from the bytes already held.
            c.cascade_scheme = Some(MapColorScheme::from_window_theme(info.window_mode));
            let look = c.current_look();
            c.set_active_look(look);
            c.view_size = (width_px, height_px);
            (c.layer.clone(), c.viewport, look)
        }
        None => {
            return VirtualViewReturn {
                dom: OptionDom::None,
                materialized: azul_core::geom::LogicalRect::new(
                    azul_core::geom::LogicalPosition::zero(),
                    bounds_logical,
                ),
                virtual_rect: azul_core::geom::LogicalRect::new(
                    azul_core::geom::LogicalPosition::zero(),
                    bounds_logical,
                ),
            };
        }
    };

    // Round the requested fractional zoom down to the nearest integer
    // tile zoom the layer supports.
    let z_int = (viewport.zoom.floor() as i32)
        .clamp(i32::from(layer.min_zoom), i32::from(layer.max_zoom)) as u8;
    let tile_count = 1u32 << u32::from(z_int);
    let frac_zoom = viewport.zoom - f32::from(z_int);
    let zoom_scale = 2.0_f32.powf(frac_zoom);

    // Convert WGS-84 → Web-Mercator-XYZ tile-space via the shared
    // projection helpers (the single source of truth, unit-tested below).
    let centre_x = lon_to_tile_x(viewport.centre_lon_deg, f64::from(tile_count)) as f32;
    let centre_y = lat_to_tile_y(viewport.centre_lat_deg, f64::from(tile_count)) as f32;

    // 256 is the Mercator tile pixel size at integer zoom; tile_px is also
    // used below to position each tile div.
    let tile_px = 256.0 * zoom_scale;
    // A tilted / rotated camera sees more of the flat plane than the
    // straight-down one: fetch the tiles the transform will reveal.
    let (over_w, over_h) = camera_overscan(&viewport, width_px, height_px);
    let (x_min, x_max, y_min, y_max) = visible_tile_range(
        centre_x,
        centre_y,
        width_px * over_w,
        height_px * over_h,
        zoom_scale,
        tile_count,
    );

    // Opt-in render trace (`AZ_MAP_DEBUG=1`): the VirtualView callback fires only
    // when the framework finds this node with real bounds — so seeing this line at
    // all confirms invocation, and the values reveal a zero / infinite / off-screen
    // grid (the usual causes of a blank map).
    if debug {
        eprintln!(
            "[map] render bounds={:.0}x{:.0} z={} centre_tile=({:.2},{:.2}) tiles x{}..{} y{}..{} \
             = {}",
            width_px,
            height_px,
            z_int,
            centre_x,
            centre_y,
            x_min,
            x_max,
            y_min,
            y_max,
            (x_max - x_min + 1).max(0) * (y_max - y_min + 1).max(0)
        );
    }

    // Queue any missing tiles as `Pending` and record this range as what the
    // view needs; the next spawn pass starts the fetches and forgets queued
    // tiles outside it. Then snapshot what to DISPLAY per visible tile, under
    // the same short borrow, dropped before the DOM is built.
    //
    // Display is a lookup, not the cache state: `drawing_for` prefers the
    // current look and otherwise takes any look already drawn for that tile.
    // So while a scheme change re-styles, the previous palette keeps painting
    // real cartography instead of the grid falling back to grey placeholders.
    // Only a tile with NO drawn look at all shows a glyph (`…` Pending / `⟳`
    // Fetching / `✗` Failed), which keeps the fetch path observable.
    //
    // A drawing is the worker's: no SVG is parsed and nothing is rasterised
    // here (it was, for every visible tile on every render). Only the visible
    // tiles are looked up - each a range of one tile's keys - not every entry
    // of the cache.
    let wanted = WantedTiles {
        z: z_int,
        x_min,
        x_max,
        y_min,
        y_max,
    };
    //
    // A tile without a drawing of its own at full opacity shows what stands
    // in for it (`tile_stack`): the coarser tile it lies in, the finer ones
    // it covers, the other look's drawing - and its own fading in on top.
    // Those stand-ins are remembered so the prune keeps them.
    let now = map_clock();
    let states: BTreeMap<MapTileId, TileDisplay> = match data.downcast_mut::<MapTileCache>() {
        Some(mut cache) => {
            cache.want_tiles(wanted, look);
            let mut out = BTreeMap::new();
            let mut stand_ins = alloc::collections::BTreeSet::new();
            for tile in wanted.tiles() {
                if out.contains_key(&tile) {
                    continue;
                }
                // Draws a tile its fetcher handed back only as SVG, once.
                drop(cache.drawing_for(tile, look));
                let stack = cache.tile_stack(tile, look, now);
                let own_key = TileStyleKey { tile, look };
                let own = stack.last().is_some_and(|p| p.key == own_key);
                let pieces: Vec<(TilePiece, DrawnTile)> = stack
                    .iter()
                    .filter_map(|p| cache.drawn.get(&p.key).map(|d| (*p, d.clone())))
                    .collect();
                for (piece, _) in &pieces {
                    if piece.key != own_key {
                        stand_ins.insert(piece.key);
                    }
                }
                let display = if pieces.is_empty() {
                    match cache.tiles.get(&own_key) {
                        Some(TileEntry::Fetching) => TileDisplay::Glyph("⟳"),
                        Some(TileEntry::Failed { .. }) => TileDisplay::Glyph("✗"),
                        _ => TileDisplay::Glyph("…"),
                    }
                } else {
                    TileDisplay::Stack { pieces, own }
                };
                out.insert(tile, display);
            }
            cache.stand_ins = stand_ins;
            // The tiles still fading in keep the view drawing; the ones done
            // are shown at full from now on.
            // (Only a fade still running moves `fade_until`: moving it to
            // every render's time would keep the fade timer drawing forever.)
            let tiles_settle = cache
                .arrived
                .values()
                .map(|at| at + TILE_FADE_SECS)
                .filter(|end| *end > now)
                .fold(now, f64::max);
            cache.arrived.retain(|_, at| now - *at < TILE_FADE_SECS);
            if tiles_settle > now {
                cache.fade_until = cache.fade_until.max(tiles_settle);
                #[cfg(feature = "std")]
                if debug {
                    std::eprintln!(
                        "[map] fade: {} tile(s) fading in until {tiles_settle:.3} (now {now:.3})",
                        cache.arrived.len()
                    );
                }
            }
            out
        }
        None => BTreeMap::new(),
    };

    // Build the visible-tile grid. Each tile div is GPU-translated
    // into its screen position; the (CSS-driven) `transform` keeps
    // pan / zoom O(1) — no relayout per frame.
    // THE CAMERA: pitch / bearing are one CSS transform on the tile canvas
    // (`camera_transform_css`). The flat view carries no transform at all,
    // so nothing changes for the default map; a tilt promotes the canvas to
    // a reference frame the compositor projects (CPU: the projective blit;
    // GPU: WebRender's 3D transforms).
    //
    // The canvas does not clip: the view root does. A turned canvas that
    // clipped would cut its tiles to its own unturned box before the turn,
    // and the view's corners would stay bare.
    let grid_css = match camera_transform_css(&viewport, width_px, height_px) {
        Some(camera) => format!(
            "position: absolute; left: 0; top: 0; width: 100%; height: 100%; {camera}"
        ),
        None => "position: absolute; left: 0; top: 0; width: 100%; height: 100%;".to_string(),
    };
    // The grid is what the user pans and zooms, so it is the node that is named:
    // one graphic, "Map", whose value says where it is looking. The tiles inside
    // are decorative parts of that graphic (see svg_string_to_dom).
    let mut grid = Dom::create_div()
        .with_css(grid_css.as_str())
        .with_accessibility_info(
            azul_core::a11y::AccessibilityInfo::named(
                "Map",
                azul_core::a11y::AccessibilityRole::Graphic,
            )
            .with_value(map_viewport_description(&viewport)),
        );

    // Pan / zoom handlers live HERE, on the VirtualView content — NOT on the
    // outer widget div. The VirtualView renders as a separate DomId painted on
    // top of the outer div, so pointer events hit-test to these tiles and never
    // bubble to the outer div's handlers. They sit on the view's root, which
    // the camera does not transform: a pointer reads in screen px there, and
    // the handlers take it through the camera themselves. Everything in the
    // view bubbles to them - the tiles in the grid, and the markers over it
    // unless a marker keeps its press. `data` is the shared cache the
    // handlers mutate; the in-place re-render they trigger re-reads it.
    // The view stands on the ground of the map's look: what a tile still
    // loading lets through, and what lies beyond the poles.
    let mut view_root = Dom::create_div().with_css(
        alloc::format!(
            "position: absolute; left: 0; top: 0; width: 100%; height: 100%; overflow: hidden; {}",
            map_ground_css(&layer)
        )
        .as_str(),
    );
    {
        use azul_core::dom::{EventFilter, HoverEventFilter};

        use crate::callbacks::{Callback, CallbackType};
        view_root = view_root
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseDown),
                data.clone(),
                Callback::from_ptr(map_on_pointer_down),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseMove),
                data.clone(),
                Callback::from_ptr(map_on_pointer_move),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseUp),
                data.clone(),
                Callback::from_ptr(map_on_pointer_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::MouseLeave),
                data.clone(),
                Callback::from_ptr(map_on_pointer_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::Scroll),
                data.clone(),
                Callback::from_ptr(map_on_scroll),
            )
            // Touch + pinch were registered on the OUTER div only, which the
            // same shadowing above made unreachable: a trackpad pinch
            // (PinchIn/PinchOut target the hovered node = a tile in THIS dom)
            // could never reach a handler. Same handlers, same data.
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchStart),
                data.clone(),
                Callback::from_ptr(map_on_pointer_down),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchMove),
                data.clone(),
                Callback::from_ptr(map_on_pointer_move),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchEnd),
                data.clone(),
                Callback::from_ptr(map_on_pointer_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::TouchCancel),
                data.clone(),
                Callback::from_ptr(map_on_pointer_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::PinchIn),
                data.clone(),
                Callback::from_ptr(map_on_pointer_move),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::PinchOut),
                data.clone(),
                Callback::from_ptr(map_on_pointer_move),
            )
            // THE CAMERA: right-drag tilts (vertical) and rotates
            // (horizontal) — MapLibre's convention; a two-finger rotate
            // gesture turns the bearing.
            .with_callback(
                EventFilter::Hover(HoverEventFilter::RightMouseDown),
                data.clone(),
                Callback::from_ptr(map_on_tilt_down),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::RightMouseUp),
                data.clone(),
                Callback::from_ptr(map_on_tilt_up),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::RotateClockwise),
                data.clone(),
                Callback::from_ptr(map_on_rotate_gesture),
            )
            .with_callback(
                EventFilter::Hover(HoverEventFilter::RotateCounterClockwise),
                data.clone(),
                Callback::from_ptr(map_on_rotate_gesture),
            );
    }

    // Every visible tile's labels, in the grid's pixel space and in the
    // world - borrowed from the drawings in `states`.
    let mut label_candidates: Vec<labels::LabelCandidate<'_>> = Vec::new();
    let mut tile_nodes = 0usize;
    // Every tile box as placed: the lines and areas are drawn over them.
    let mut tile_boxes: Vec<overlay::TileBox> = Vec::new();

    for x in x_min..=x_max {
        for y in y_min..=y_max {
            // Tile id wraps horizontally (the column past ±180° shows the far
            // side of the world); the *screen* position uses the raw un-wrapped
            // column so the wrapped tile lands seamlessly in the gutter.
            let id = MapTileId {
                z: z_int,
                x: wrap_tile_x(x, tile_count),
                y: y as u32,
            };
            // Derive each tile's on-screen box from the ROUNDED origins of THIS
            // tile and the NEXT one along each axis, so neighbours always share an
            // exact edge — no gaps, no overlaps — at fractional zoom too. A fixed
            // `tile_px.round()` size drifts out of step with the per-tile rounded
            // origin the moment `tile_px` isn't a whole number (any non-integer
            // zoom, e.g. a scroll-wheel notch), scattering the tiles into a
            // disconnected grid. At integer zoom `tile_px` is exactly 256, so each
            // span is exactly 256 and this is identical to the previous behaviour.
            let proj = |coord: f32, centre: f32, span_px: f32| {
                ((coord - centre) * tile_px + span_px * 0.5).round() as i32
            };
            let screen_x = proj(x as f32, centre_x, width_px);
            let screen_y = proj(y as f32, centre_y, height_px);
            // `saturating_sub`: `proj` ends in `as i32`, which SATURATES a
            // non-finite or out-of-range float to i32::MIN / i32::MAX. A viewport
            // whose zoom is `f32::INFINITY` therefore puts the two projected
            // origins at opposite ends of i32, and a plain `-` overflows — an
            // abort in an overflow-checked build (these run inside an `extern "C"`
            // render callback, so the panic does not unwind) and a wrapped,
            // nonsensical tile size in release.
            let size_w = proj(x as f32 + 1.0, centre_x, width_px)
                .saturating_sub(screen_x)
                .max(1);
            let size_h = proj(y as f32 + 1.0, centre_y, height_px)
                .saturating_sub(screen_y)
                .max(1);

            // A tile with nothing to show yet paints nothing: the view's
            // ground shows through, in the look's land colour, light or dark.
            // A tile shown by a stand-in clips it: the stand-in is larger
            // than the box.
            let clips = matches!(
                states.get(&id),
                Some(TileDisplay::Stack { pieces, own }) if !*own || pieces.len() > 1
            );
            let chrome = if clips { "overflow: hidden;" } else { "" };
            let style = alloc::format!(
                "position: absolute; left: {screen_x}px; top: {screen_y}px; width: {size_w}px; \
                 height: {size_h}px; {chrome}"
            );

            // KEYED by the tile (the raw column: at zoom 0-1 one tile can show
            // twice, wrapped), never by its place: a pan moves every tile, and
            // the reconcile of the view's next render pairs each with itself
            // by key instead of by position.
            let mut tile_div = Dom::create_div()
                .with_css(style.as_str())
                .with_key(("azul-map-tile", z_int, x, y));
            tile_nodes += 1;
            tile_boxes.push(overlay::TileBox {
                raw_x: x,
                x: id.x,
                y: id.y,
                left: screen_x,
                top: screen_y,
                width: size_w,
                height: size_h,
            });

            // A drawn tile is its image (the worker's, shared - not drawn
            // again), over whatever stands in for it while it fades in.
            match states.get(&id) {
                Some(TileDisplay::Stack { pieces, own }) => {
                    let last = pieces.len().saturating_sub(1);
                    for (index, (piece, drawn)) in pieces.iter().enumerate() {
                        if *own && index == last {
                            tile_div = tile_div.with_child(drawn_tile_dom(
                                drawn,
                                z_int,
                                x,
                                y,
                                piece.opacity,
                            ));
                            continue;
                        }
                        // A stand-in, placed on the same rounded grid as the
                        // tiles so its edges meet theirs exactly.
                        let left = proj(x as f32 + piece.left as f32, centre_x, width_px);
                        let right =
                            proj(x as f32 + (piece.left + piece.size) as f32, centre_x, width_px);
                        let top = proj(y as f32 + piece.top as f32, centre_y, height_px);
                        let bottom =
                            proj(y as f32 + (piece.top + piece.size) as f32, centre_y, height_px);
                        if let Some(node) = stand_in_dom(
                            drawn,
                            left.saturating_sub(screen_x),
                            top.saturating_sub(screen_y),
                            right.saturating_sub(left).max(1),
                            bottom.saturating_sub(top).max(1),
                            piece.opacity,
                        ) {
                            tile_div = tile_div.with_child(node);
                        }
                    }
                    // The labels leave the tile here and are laid out over
                    // the whole grid below, in its pixel space: the tile's
                    // own, else the ones of what stands in for it.
                    let (sw, sh) = (size_w as f32, size_h as f32);
                    let offered: Vec<((f64, f64), &TileLabel, MapTileId)> = match pieces.last() {
                        Some((_, drawn)) if *own => drawn
                            .labels
                            .iter()
                            .map(|l| {
                                (
                                    (f64::from(l.x) / 256.0, f64::from(l.y) / 256.0),
                                    l,
                                    id,
                                )
                            })
                            .collect(),
                        _ => stand_in_labels(pieces),
                    };
                    for ((u, v), label, from) in offered {
                        label_candidates.push(labels::LabelCandidate {
                            x: screen_x as f32 + u as f32 * sw,
                            y: screen_y as f32 + v as f32 * sh,
                            label,
                            world: label_world(from, label),
                        });
                    }
                }
                // The fetch state, as text over the tile, only for the debug
                // log's reader (`AZ_MAP_DEBUG`): the map shows its ground.
                other if debug => {
                    let state_tag = match other {
                        Some(TileDisplay::Glyph(g)) => *g,
                        _ => "",
                    };
                    tile_div = tile_div.with_child(
                        crate::widgets::widget_p_with_text(alloc::format!(
                            "{state_tag} z{z_int}/{x}/{y}"
                        ))
                        .with_css(
                            "position: absolute; left: 4px; top: 4px; font-size: 11px; color: \
                             #888;",
                        ),
                    );
                }
                _ => {}
            }

            grid = grid.with_child(tile_div);
        }
    }

    // The lines and areas lie on the ground: over the tiles, under the
    // labels, inside the grid so the camera turns and tilts them with it.
    // Their parts per tile come from the overlay cache, cut once per zoom.
    // A marker's handlers reach the map through this handle on its cache.
    let marker_cache = data.clone();
    let markers: Vec<Dom> = match data.downcast_mut::<MapTileCache>() {
        Some(mut guard) => {
            let cache = &mut *guard;
            let overlays = cache.overlays.as_slice();
            for node in overlay::ground_nodes(
                &mut cache.overlay_cache,
                overlays,
                z_int,
                &tile_boxes,
                tile_px,
            ) {
                grid = grid.with_child(node);
            }
            // The markers stand on their places' screen points: the grid
            // point of the place, through the camera.
            let camera = overlay::MapCamera::of(&viewport, width_px, height_px);
            let place = |coord: MapLatLon| {
                let p = grid_point(&viewport, coord, width_px, height_px);
                match &camera {
                    Some(camera) => camera.project(p),
                    None => Some(p),
                }
            };
            overlay::marker_nodes(overlays, &place, width_px, height_px, &marker_cache)
        }
        None => Vec::new(),
    };

    // The labels, over every tile (a tile painted later would cover the
    // part of a label that crosses into it). A turned or tilted camera shows
    // more of the grid than its box: keep the labels it may reveal.
    let label_margin = if camera_transform_css(&viewport, width_px, height_px).is_some() {
        width_px.max(height_px) * 0.5
    } else {
        0.0
    };
    // Placed through the cache's memory of the last frames, so a label keeps
    // its slot, its identity and its node across pans, zooms and tiles.
    let label_view = labels::LabelView {
        width: width_px,
        height: height_px,
        margin: label_margin,
        zoom: viewport.zoom,
        centre: (
            f64::from(centre_x) / f64::from(tile_count),
            f64::from(centre_y) / f64::from(tile_count),
        ),
    };
    let mut label_nodes = 0usize;
    if let Some(mut cache) = data.downcast_mut::<MapTileCache>() {
        let frame = cache.labels.place(&label_candidates, &label_view, now);
        if frame.settled_at > now {
            cache.fade_until = cache.fade_until.max(frame.settled_at);
            #[cfg(feature = "std")]
            if debug {
                std::eprintln!(
                    "[map] fade: labels fading until {:.3} (now {now:.3}, {} candidates, {} drawn)",
                    frame.settled_at,
                    label_candidates.len(),
                    frame.placed.len()
                );
            }
        }
        for placed in &frame.placed {
            let label = match placed.from {
                labels::PlacedFrom::Candidate(i) => Some(label_candidates[i].label),
                labels::PlacedFrom::Remembered(i) => cache.labels.remembered(i),
            };
            let Some(label) = label else {
                continue;
            };
            // Keyed by the label's identity: the same label is the same node
            // next frame, whichever tile offers it then.
            grid = grid.with_child(
                label_dom(placed.x, placed.y, label, &viewport, placed.opacity)
                    .with_key(("azul-map-label", placed.id)),
            );
            label_nodes += 1;
        }
    }

    if let Some(started) = started {
        println!(
            "AZ_MAP_RENDER {} {tile_nodes} {label_nodes}",
            started.elapsed().as_micros()
        );
    }

    // The view: the grid (under the camera), then the markers over it in a
    // pane the camera leaves alone, so they stand upright.
    view_root = view_root.with_child(grid);
    if !markers.is_empty() {
        let mut pane = Dom::create_div().with_css(
            "position: absolute; left: 0; top: 0; width: 100%; height: 100%;",
        );
        for marker in markers {
            pane = pane.with_child(marker);
        }
        view_root = view_root.with_child(pane);
    }

    VirtualViewReturn {
        dom: OptionDom::Some(view_root),
        materialized: azul_core::geom::LogicalRect::new(
            azul_core::geom::LogicalPosition::zero(),
            bounds_logical,
        ),
        virtual_rect: azul_core::geom::LogicalRect::new(
            azul_core::geom::LogicalPosition::zero(),
            bounds_logical,
        ),
    }
}

#[cfg(test)]
mod label_tests {
    use super::*;

    /// A tile as the decoder writes it: the geometry, then the label block.
    const SVG: &str = "<svg viewBox=\"0 0 256 256\"><rect width=\"256\" height=\"256\" \
                       fill=\"#fff\" /><g id=\"labels\"><text x=\"10.50\" y=\"20.25\" \
                       font-size=\"12.0\" fill=\"#123456\" stroke=\"#ffffff\" \
                       stroke-width=\"2.5\" paint-order=\"stroke\" text-anchor=\"middle\" \
                       dominant-baseline=\"central\" data-kind=\"place\" \
                       data-priority=\"205\">A &amp; B</text><text x=\"100.00\" y=\"50.00\" \
                       font-size=\"10.5\" fill=\"#444444\" stroke=\"#ffffff\" \
                       data-kind=\"waterway\" data-priority=\"1050\" font-style=\"italic\" \
                       transform=\"rotate(-32.50 100.00 50.00)\">River</text></g></svg>";

    fn label(text: &str, priority: i32, kind: &str) -> TileLabel {
        TileLabel {
            x: 0.0,
            y: 0.0,
            text: text.to_string(),
            size: 12.0,
            fill: "#333333".to_string(),
            halo: "#ffffff".to_string(),
            priority,
            kind: kind.to_string(),
            italic: false,
            angle: 0.0,
        }
    }

    fn at_zoom(zoom: f32) -> MapViewport {
        MapViewport {
            zoom,
            ..MapViewport::default()
        }
    }

    #[test]
    fn a_tile_svg_splits_into_its_geometry_and_its_labels() {
        let (geometry, labels) = split_tile_svg(SVG);
        assert_eq!(
            geometry,
            "<svg viewBox=\"0 0 256 256\"><rect width=\"256\" height=\"256\" fill=\"#fff\" \
             /></svg>"
        );
        assert_eq!(labels.len(), 2);
        let a = &labels[0];
        assert_eq!((a.x, a.y, a.size), (10.5, 20.25, 12.0));
        assert_eq!(a.text, "A & B");
        assert_eq!(
            (a.fill.as_str(), a.halo.as_str(), a.kind.as_str()),
            ("#123456", "#ffffff", "place")
        );
        assert_eq!((a.priority, a.italic, a.angle), (205, false, 0.0));
        let b = &labels[1];
        assert!(b.italic);
        assert!((b.angle + 32.5).abs() < 1e-4, "{}", b.angle);

        let plain = "<svg><rect /></svg>";
        let (geometry, labels) = split_tile_svg(plain);
        assert!(matches!(geometry, alloc::borrow::Cow::Borrowed(g) if g == plain));
        assert!(labels.is_empty());
        assert!(parse_tile_labels("<g id=\"labels\"><text x=\"1\" y=\"2\">no close").is_empty());
        assert!(parse_tile_labels("<text y=\"1\">no x</text>").is_empty());
    }

    #[test]
    fn labels_never_overlap_repeat_or_leave_the_view() {
        let vp = at_zoom(12.0);
        let doms = |c: Vec<(f32, f32, TileLabel)>, vp: &MapViewport| {
            map_label_doms(c, 800.0, 600.0, vp, 0.0).len()
        };
        // Two labels on one spot: one is shown.
        let two = vec![
            (100.0, 100.0, label("Town", 500, "place")),
            (102.0, 101.0, label("Cafe", 1400, "poi")),
        ];
        assert_eq!(doms(two, &vp), 1);
        // A name again close by: once; far away: twice.
        let road = |x: f32, y: f32| (x, y, label("Main", 1300, "transportation_name"));
        assert_eq!(doms(vec![road(100.0, 100.0), road(100.0, 250.0)], &vp), 1);
        assert_eq!(doms(vec![road(100.0, 100.0), road(500.0, 400.0)], &vp), 2);
        // Outside the view: none.
        let gone = vec![
            (-200.0, 100.0, label("West", 500, "place")),
            (100.0, 900.0, label("South", 500, "place")),
        ];
        assert_eq!(doms(gone, &vp), 0);
        // House numbers from zoom 17 on.
        let house = || vec![(100.0, 100.0, label("12", 3000, "housenumber"))];
        assert_eq!(doms(house(), &at_zoom(16.0)), 0);
        assert_eq!(doms(house(), &at_zoom(18.0)), 1);
    }
}

#[cfg(test)]
mod camera_tests {
    use super::*;

    fn vp(pitch: f32, bearing: f32) -> MapViewport {
        MapViewport {
            pitch_deg: pitch,
            bearing_deg: bearing,
            ..MapViewport::default()
        }
    }

    #[test]
    fn the_flat_view_has_no_transform_and_no_overscan() {
        assert_eq!(camera_transform_css(&vp(0.0, 0.0), 800.0, 600.0), None);
        assert_eq!(camera_overscan(&vp(0.0, 0.0), 800.0, 600.0), (1.0, 1.0));
        assert_eq!(
            camera_transform_css(&vp(0.001, -0.001), 800.0, 600.0),
            None,
            "sub-0.01deg is flat"
        );
    }

    #[test]
    fn pitch_and_bearing_become_one_perspective_transform_about_the_centre() {
        let css = camera_transform_css(&vp(45.0, 30.0), 800.0, 600.0).expect("a tilt transforms");
        assert!(css.contains("perspective(1200px)"), "{css}");
        assert!(css.contains("rotateX(45.00deg)"), "{css}");
        assert!(css.contains("rotate(30.00deg)"), "{css}");
        assert!(css.contains("transform-origin: 50% 50%"), "{css}");
        // the widget API clamps and normalises
        let w = MapWidget::create(MapTileLayer::default())
            .with_pitch(95.0)
            .with_bearing(370.0);
        assert_eq!(w.viewport.pitch_deg, MAX_PITCH_DEG);
        assert!((w.viewport.bearing_deg - 10.0).abs() < 1e-4);
        assert_eq!(clamp_pitch(f32::NAN), 0.0);
        assert_eq!(normalize_bearing(-190.0), 170.0);
        assert_eq!(normalize_bearing(180.0), -180.0);
    }

    #[test]
    fn a_tilted_camera_fetches_more_rows_and_a_rotated_one_a_bounding_box() {
        let (w, h) = camera_overscan(&vp(60.0, 0.0), 800.0, 600.0);
        assert!((h - 2.0).abs() < 1e-4, "max pitch doubles the rows: {h}");
        assert!(w > 1.0 && w < 2.0, "{w}");
        let (w, h) = camera_overscan(&vp(0.0, 90.0), 800.0, 600.0);
        assert!(
            (w - 600.0 / 800.0).abs() < 1e-4 && (h - 800.0 / 600.0).abs() < 1e-4,
            "a 90deg turn swaps the sides: {w} {h}"
        );
        let (w, h) = camera_overscan(&vp(0.0, 45.0), 800.0, 800.0);
        assert!(
            (w - core::f32::consts::SQRT_2).abs() < 1e-3
                && (h - core::f32::consts::SQRT_2).abs() < 1e-3
        );
    }

    #[test]
    fn a_right_drag_tilts_up_and_turns_clockwise_within_the_limits() {
        let (b, p) = camera_drag(0.0, 0.0, 40.0, -20.0);
        assert!((b - 20.0).abs() < 1e-4, "40 px right = +20deg bearing: {b}");
        assert!((p - 10.0).abs() < 1e-4, "20 px up = +10deg pitch: {p}");
        let (_, p) = camera_drag(0.0, 55.0, 0.0, -100.0);
        assert_eq!(p, MAX_PITCH_DEG, "pitch is clamped");
        let (_, p) = camera_drag(0.0, 5.0, 0.0, 100.0);
        assert_eq!(p, 0.0, "…at both ends");
        let (b, _) = camera_drag(170.0, 0.0, 40.0, 0.0);
        assert!((b + 170.0).abs() < 1e-4, "bearing wraps: {b}");
    }
}

#[cfg(test)]
mod theme_tests {
    use azul_core::window::DarkLightMode;

    use super::*;

    #[test]
    fn a_theme_is_one_cartography_with_a_light_and_a_dark_half() {
        // `System` is the platform family, taken to whichever half the window is.
        let light = MapTheme::System.look(MapColorScheme::Light);
        let dark = MapTheme::System.look(MapColorScheme::Dark);
        assert!(!light.is_dark() && dark.is_dark(), "{light:?} / {dark:?}");
        assert!(!light.sheet().is_empty() && !dark.sheet().is_empty());
        assert_eq!(
            light,
            MapTheme::platform_family().look(MapColorScheme::Light)
        );
        // Every theme has both halves, and the half says which it is.
        for theme in [
            MapTheme::Positron,
            MapTheme::Bright,
            MapTheme::Liberty,
            MapTheme::Google,
            MapTheme::Apple,
        ] {
            let l = theme.look(MapColorScheme::Light);
            let d = theme.look(MapColorScheme::Dark);
            assert!(!l.is_dark() && d.is_dark(), "{theme:?}: {l:?} / {d:?}");
            assert!(
                !l.sheet().is_empty() && !d.sheet().is_empty(),
                "{theme:?} must have a sheet for both halves"
            );
            assert_eq!(theme.stylesheet(DarkLightMode::Light).as_str(), l.sheet());
            assert_eq!(theme.stylesheet(DarkLightMode::Dark).as_str(), d.sheet());
        }
        // Apple is ONE theme: the dark window picks its dark palette, no
        // second variant needed.
        assert_eq!(
            MapTheme::Apple.look(MapColorScheme::Light),
            MapLook::AppleLight
        );
        assert_eq!(
            MapTheme::Apple.look(MapColorScheme::Dark),
            MapLook::AppleDark
        );
        // The light-only OpenFreeMap designs share Dark Matter as their dark half.
        for theme in [MapTheme::Positron, MapTheme::Bright, MapTheme::Liberty] {
            assert_eq!(theme.look(MapColorScheme::Dark), MapLook::DarkMatter);
        }
        assert!(MapTheme::Custom
            .stylesheet(DarkLightMode::Light)
            .as_str()
            .is_empty());
        assert_eq!(
            MapLook::DarkMatter.stylesheet().as_str(),
            MapLook::DarkMatter.sheet()
        );
    }

    #[test]
    fn a_custom_sheet_wins_over_a_preset_and_with_theme_credits_the_design() {
        let layer = MapTileLayer::default().with_theme(MapTheme::Positron);
        assert_eq!(
            layer.effective_style_css(DarkLightMode::Light).as_str(),
            super::super::map_themes::POSITRON
        );
        assert_eq!(
            layer.effective_style_css(DarkLightMode::Dark).as_str(),
            super::super::map_themes::DARK,
            "the dark window gets the theme's dark half"
        );
        assert!(
            layer.attribution.as_str().contains("Positron ©"),
            "the CC BY design credit must reach the attribution: {}",
            layer.attribution.as_str()
        );
        assert!(
            layer.attribution.as_str().contains("Dark Matter ©"),
            "…and so must the dark half's: {}",
            layer.attribution.as_str()
        );
        // with_theme twice does not duplicate the credit
        let twice = layer.clone().with_theme(MapTheme::Positron);
        assert_eq!(twice.attribution.as_str().matches("Positron ©").count(), 1);

        let mut custom = MapTileLayer::default().with_theme(MapTheme::Apple);
        custom.style_css = AzString::from("water { fill: #123456; }");
        assert_eq!(
            custom.effective_style_css(DarkLightMode::Dark).as_str(),
            "water { fill: #123456; }"
        );
        // authored looks carry no third-party credit
        assert!(
            MapLook::AppleLight.credit_str().is_empty()
                && MapLook::GoogleLight.credit_str().is_empty()
        );
        assert_eq!(
            MapTheme::Positron.credit(DarkLightMode::Light).as_str(),
            MapLook::Positron.credit_str()
        );
        assert_eq!(
            MapTheme::Positron.credit(DarkLightMode::Dark).as_str(),
            MapLook::DarkMatter.credit_str()
        );
        // System credits BOTH halves' designs where they have one
        let sys = MapTileLayer::default().with_theme(MapTheme::System);
        let l = MapTheme::System.look(MapColorScheme::Light).credit_str();
        let d = MapTheme::System.look(MapColorScheme::Dark).credit_str();
        assert!(l.is_empty() || sys.attribution.as_str().contains(l));
        assert!(d.is_empty() || sys.attribution.as_str().contains(d));
    }

    #[test]
    fn changing_the_look_re_keys_the_cache_and_keeps_the_decoded_tile() {
        let mut cache = MapTileCache::new(MapTileLayer::default(), MapViewport::default());
        let id = MapTileId { z: 1, x: 0, y: 0 };
        let look_a = cache.key_at_current_look(id);
        cache.mark_tile_ready(look_a, AzString::from("<svg/>"));
        assert!(
            !cache.set_active_look(cache.active_look),
            "same look: nothing to do"
        );
        assert!(matches!(cache.tiles[&look_a], TileEntry::Ready { .. }));
        assert!(cache.set_active_look(MapLook::DarkMatter));
        // A look change RE-KEYS the lookup; it must never invalidate geometry
        // that is already decoded. Look A's tile stays Ready and instantly
        // available if the user flips back.
        assert!(
            matches!(cache.tiles[&look_a], TileEntry::Ready { .. }),
            "a look change must not discard a decoded tile"
        );
        assert_eq!(cache.active_look, MapLook::DarkMatter);
        assert_eq!(
            cache
                .layer
                .effective_style_css_for(cache.active_look)
                .as_str(),
            super::super::map_themes::DARK
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64, eps: f64) {
        assert!((a - b).abs() < eps, "expected {a} ≈ {b} (within {eps})");
    }

    #[test]
    fn wrap_lon_keeps_in_range() {
        approx(wrap_lon(0.0), 0.0, 1e-9);
        approx(wrap_lon(179.0), 179.0, 1e-9);
        approx(wrap_lon(-179.0), -179.0, 1e-9);
        // Past the antimeridian wraps to the other side.
        approx(wrap_lon(181.0), -179.0, 1e-9);
        approx(wrap_lon(-181.0), 179.0, 1e-9);
        // 540° ≡ 180° ≡ -180° — the antimeridian normalises to -180.
        approx(wrap_lon(540.0), -180.0, 1e-9);
        // Anything fed in must come out within [-180, 180].
        for raw in [-1234.5, -360.0, 360.0, 999.9] {
            let w = wrap_lon(raw);
            assert!((-180.0..=180.0).contains(&w), "{raw} → {w} out of range");
        }
    }

    #[test]
    fn build_tile_url_substitutes_zxy() {
        let tile = MapTileId {
            z: 11,
            x: 327,
            y: 791,
        };
        assert_eq!(
            build_tile_url("https://t.example/{z}/{x}/{y}.pbf", tile),
            "https://t.example/11/327/791.pbf"
        );
        // Repeated and out-of-order placeholders both resolve.
        assert_eq!(
            build_tile_url("{y}-{x}-{z}-{z}", MapTileId { z: 3, x: 4, y: 5 }),
            "5-4-3-3"
        );
    }

    #[test]
    fn lon_tile_endpoints() {
        // At zoom 0 the world is one tile: -180° → 0, +180° → 1.
        approx(lon_to_tile_x(-180.0, 1.0), 0.0, 1e-9);
        approx(lon_to_tile_x(180.0, 1.0), 1.0, 1e-9);
        approx(lon_to_tile_x(0.0, 1.0), 0.5, 1e-9);
        // Greenwich at zoom 1 (2 tiles wide) sits on the seam.
        approx(lon_to_tile_x(0.0, 2.0), 1.0, 1e-9);
    }

    #[test]
    fn lat_tile_equator_and_symmetry() {
        // Equator maps to the vertical centre of the map.
        approx(lat_to_tile_y(0.0, 1.0), 0.5, 1e-9);
        // North is above (smaller y) and is mirror-symmetric to south.
        let north = lat_to_tile_y(45.0, 1.0);
        let south = lat_to_tile_y(-45.0, 1.0);
        assert!(north < 0.5 && south > 0.5);
        approx(north + south, 1.0, 1e-9);
    }

    #[test]
    #[allow(clippy::cast_precision_loss)] // bounded layout/render numeric cast
    fn projection_round_trips() {
        // Forward then inverse must return the original coordinate, for
        // a handful of real-world points across several zooms.
        let points = [
            (37.7749, -122.4194), // San Francisco
            (51.5074, -0.1278),   // London
            (-33.8688, 151.2093), // Sydney
            (0.0, 0.0),           // null island
        ];
        for z in [0u32, 5, 11, 18] {
            let tc = (1u64 << z) as f64;
            for (lat, lon) in points {
                let x = lon_to_tile_x(lon, tc);
                let y = lat_to_tile_y(lat, tc);
                approx(tile_x_to_lon(x, tc), lon, 1e-6);
                approx(tile_y_to_lat(y, tc), lat, 1e-6);
            }
        }
    }

    #[test]
    fn pan_up_reveals_north_in_both_hemispheres() {
        // The drag convention the demo's arrow buttons must follow: dragging
        // the CONTENT down (+dy) recentres on a HIGHER latitude (reveals the
        // north); dragging it up reveals the south — in both hemispheres.
        // The demo's "↑" once added a tile-space dy (y grows south) straight
        // to latitude and panned south.
        for lat in [37.7749, -33.8688, 0.0] {
            let (_, down) = pan_viewport(lat, 0.0, 4.0, 0.0, 128.0);
            let (_, up) = pan_viewport(lat, 0.0, 4.0, 0.0, -128.0);
            assert!(
                down > lat,
                "content dragged down must reveal the north: {lat} → {down}"
            );
            assert!(
                up < lat,
                "content dragged up must reveal the south: {lat} → {up}"
            );
        }
    }

    #[test]
    fn wheel_zoom_step_is_proportional_and_bounded() {
        // A mouse notch (3 lines × 20 px) keeps the half-level it always had.
        approx(f64::from(wheel_zoom_step(60.0)), 0.5, 1e-6);
        approx(f64::from(wheel_zoom_step(-60.0)), -0.5, 1e-6);
        // A precise trackpad delta is charged for what it is.
        approx(f64::from(wheel_zoom_step(6.0)), 0.05, 1e-6);
        // No event moves more than half a level, however violent.
        approx(f64::from(wheel_zoom_step(10_000.0)), 0.5, 1e-6);
        approx(f64::from(wheel_zoom_step(-10_000.0)), -0.5, 1e-6);
        // Nothing in, nothing out.
        assert_eq!(wheel_zoom_step(0.0), 0.0);
        assert_eq!(wheel_zoom_step(f32::NAN), 0.0);
    }

    #[test]
    fn a_trackpad_flick_no_longer_runs_to_the_zoom_cap() {
        // One two-finger flick: ~40 events of a few px each plus momentum.
        let events: Vec<f32> = (0..40).map(|i| if i < 20 { 8.0 } else { 2.0 }).collect();
        let total: f32 = events.iter().map(|d| wheel_zoom_step(*d)).sum();
        // The old signum() * 0.5 charged 40 × 0.5 = 20 levels — past any cap.
        assert!(
            total < 3.0,
            "a flick must stay within a couple of levels, got {total}"
        );
        assert!(
            total > 0.5,
            "a flick must still zoom noticeably, got {total}"
        );
    }

    #[test]
    fn pending_tiles_are_fetched_centre_out() {
        // Viewport centred on the middle of tile (2, 2) at zoom 2 (4×4 world):
        // x = 2.5 → lon 45°, y = 2.5 → its latitude via the inverse projection.
        let layer = MapTileLayer::default();
        let viewport = MapViewport {
            centre_lat_deg: tile_y_to_lat(2.5, 4.0),
            centre_lon_deg: tile_x_to_lon(2.5, 4.0),
            zoom: 2.0,
            ..MapViewport::default()
        };
        let mut cache = MapTileCache::new(layer, viewport);
        for x in 0..4 {
            for y in 0..4 {
                cache.insert_tile(MapTileId { z: 2, x, y }, TileEntry::Pending);
            }
        }
        // A leftover from the previous zoom, which the (z, x, y) key order
        // used to fetch FIRST.
        cache.insert_tile(MapTileId { z: 1, x: 0, y: 0 }, TileEntry::Pending);
        // Tiles already in flight / ready are not re-queued.
        cache.insert_tile(MapTileId { z: 2, x: 9, y: 9 }, TileEntry::Fetching);

        // The queue is keyed by (tile, look); this test is about the ORDER the
        // coordinates come out in, so drop the (single, uniform) look here.
        let order: Vec<MapTileId> = cache
            .pending_tiles_nearest_first()
            .into_iter()
            .map(|k| k.tile)
            .collect();
        assert_eq!(order.len(), 17, "{order:?}");
        assert_eq!(
            order[0],
            MapTileId { z: 2, x: 2, y: 2 },
            "the tile under the centre first"
        );
        let ring: std::collections::BTreeSet<MapTileId> = order[..9].iter().copied().collect();
        for x in 1..=3 {
            for y in 1..=3 {
                assert!(
                    ring.contains(&MapTileId { z: 2, x, y }),
                    "3×3 ring before the edge: {order:?}"
                );
            }
        }
        assert_eq!(
            *order.last().unwrap(),
            MapTileId { z: 1, x: 0, y: 0 },
            "another zoom's leftover last"
        );
        assert!(
            !order.contains(&MapTileId { z: 2, x: 9, y: 9 }),
            "in-flight tiles are not pending"
        );
    }

    #[test]
    fn pan_zero_drag_is_identity() {
        // No movement → centre unchanged (lon/lat already in range).
        let (lon, lat) = pan_viewport(37.0, -122.0, 11.0, 0.0, 0.0);
        approx(lon, -122.0, 1e-9);
        approx(lat, 37.0, 1e-9);
    }

    #[test]
    fn pan_right_decreases_longitude() {
        // Dragging content right (+dx) recentres on a lower longitude.
        let (lon, _) = pan_viewport(0.0, 0.0, 0.0, 100.0, 0.0);
        assert!(lon < 0.0, "drag right should lower longitude, got {lon}");
        // Dragging left (-dx) is the mirror.
        let (lon_left, _) = pan_viewport(0.0, 0.0, 0.0, -100.0, 0.0);
        approx(lon_left, -lon, 1e-9);
    }

    #[test]
    fn pan_step_scales_inversely_with_zoom() {
        // Each extra zoom level doubles the world size, so the same pixel
        // drag should move the centre half as far in degrees.
        let (lon_z0, _) = pan_viewport(0.0, 0.0, 0.0, 50.0, 0.0);
        let (lon_z1, _) = pan_viewport(0.0, 0.0, 1.0, 50.0, 0.0);
        approx(lon_z1, lon_z0 / 2.0, 1e-9);
    }

    #[test]
    fn pan_clamps_latitude_to_mercator_limit() {
        // A huge vertical drag can't push the centre past ±85°.
        let (_, lat_north) = pan_viewport(84.0, 0.0, 0.0, 0.0, 1.0e6);
        assert!((-85.0..=85.0).contains(&lat_north));
        let (_, lat_south) = pan_viewport(-84.0, 0.0, 0.0, 0.0, -1.0e6);
        assert!((-85.0..=85.0).contains(&lat_south));
    }

    #[test]
    fn pan_wraps_longitude_across_antimeridian() {
        // Starting near +180 and panning further east wraps into negatives
        // rather than producing an out-of-range longitude.
        let (lon, _) = pan_viewport(0.0, 179.0, 0.0, -100.0, 0.0);
        assert!((-180.0..180.0).contains(&lon), "lon {lon} out of range");
    }

    fn viewport_at(zoom: f32) -> MapViewport {
        MapViewport {
            centre_lat_deg: 0.0,
            centre_lon_deg: 0.0,
            zoom,
            bearing_deg: 0.0,
            pitch_deg: 0.0,
        }
    }

    #[test]
    fn merge_shares_old_cache_so_worker_writebacks_survive_relayout() {
        // THE regression behind the blank map: the merge must SHARE the previous
        // cache (the very `RefAny` the fetch-worker threads cloned at spawn), not
        // copy its tiles into a freshly-built one. With a copy, a tile that writes
        // back AFTER a relayout lands in the orphaned old cache and never renders.
        // Here we prove a post-merge writeback through a retained handle is
        // visible in the merged cache — i.e. they are one shared allocation.
        let tile = MapTileId { z: 5, x: 1, y: 2 };
        let old_cache = MapTileCache::new(MapTileLayer::default(), viewport_at(5.0));
        let old_ref = RefAny::new(old_cache);
        // A worker thread keeps THIS clone and writes into it after the relayout.
        let mut worker_handle = old_ref.clone();
        // dom() rebuilds a fresh, empty cache (default viewport) each relayout.
        let new_cache = MapTileCache::new(MapTileLayer::default(), viewport_at(9.0));

        let mut merged = merge_map_tile_cache(RefAny::new(new_cache), old_ref);

        // Worker finishes a fetch AFTER the merge and stamps the tile Ready on its
        // retained handle...
        worker_handle
            .downcast_mut::<MapTileCache>()
            .unwrap()
            .insert_tile(
                tile,
                TileEntry::Ready {
                    svg: AzString::from("<svg/>"),
                },
            );

        // ...and it IS visible through the merged cache (shared storage). With the
        // old copy-merge this assertion failed — the tile was stranded.
        let g = merged.downcast_ref::<MapTileCache>().unwrap();
        assert!(
            g.tile_entry(tile).is_some(),
            "a worker writeback after relayout must reach the rendered cache"
        );
    }

    #[test]
    fn merge_adopts_build_viewport_but_keeps_tiles() {
        // CONTRACT (changed 2026-06-10): `with_viewport()` is authoritative on
        // every rebuild. App callbacks (zoom buttons / Recentre / Locate)
        // mutate app state and RefreshDom; the old merge kept the persistent
        // cache's viewport "intact", silently discarding those changes — the
        // demo's +/− buttons fired but did nothing. Widget-internal drags stay
        // consistent because the on_viewport_changed hook mirrors them into
        // app state, which the next build passes back via with_viewport().
        // Tiles and the fetch worker stay with the persistent cache: workers
        // hold clones of that very RefAny, so writebacks keep landing in it.
        let mut old_cache = MapTileCache::new(MapTileLayer::default(), viewport_at(5.0));
        old_cache.viewport.zoom = 7.0; // internal state from previous frames
        let tile = MapTileId { z: 2, x: 1, y: 1 };
        old_cache.insert_tile(
            tile,
            TileEntry::Ready {
                svg: "<svg/>".into(),
            },
        );

        let new_cache = MapTileCache::new(MapTileLayer::default(), viewport_at(2.0));

        let mut merged = merge_map_tile_cache(RefAny::new(new_cache), RefAny::new(old_cache));
        let g = merged.downcast_ref::<MapTileCache>().unwrap();
        // The build's viewport wins…
        approx(
            f64::from(g.viewport.zoom),
            f64::from(viewport_at(2.0).zoom),
            1e-6,
        );
        // …while the fetched tiles survive in the same allocation.
        assert!(
            g.tile_entry(tile).is_some(),
            "fetched tiles must survive the merge (workers write into this cache)"
        );
    }

    #[test]
    fn tile_range_is_the_visible_tiles_plus_one_per_axis() {
        // 512x512 at zoom-scale 1 (256 px tiles), centred on a tile corner: the
        // view covers exactly tiles 7..=8 on each axis. One tile of padding per
        // axis (edges tie, so it goes low) → 6..=8, three tiles each way.
        let (x0, x1, y0, y1) = visible_tile_range(8.0, 8.0, 512.0, 512.0, 1.0, 16);
        assert_eq!((x0, x1), (6, 8));
        assert_eq!((y0, y1), (6, 8));
    }

    /// The live map that exposed the over-fetch: 874x523 at z6, centre tile
    /// (34.91, 22.19). Visible = 4x3; with one tile of padding per axis on the
    /// nearer side = 5x4 = 20. It used to request 7x6 = 42.
    #[test]
    fn the_async_example_map_requests_twenty_tiles_not_forty_two() {
        let (x0, x1, y0, y1) = visible_tile_range(34.91, 22.19, 874.0, 523.0, 1.0, 64);
        // left edge 33.20 is 0.20 from tile 32, right edge 36.62 is 0.38 from 37
        assert_eq!(
            (x0, x1),
            (32, 36),
            "4 visible columns + 1 on the nearer (left) side"
        );
        // top edge 21.17 is 0.17 from row 20, bottom edge 23.21 is 0.79 from 24
        assert_eq!(
            (y0, y1),
            (20, 23),
            "3 visible rows + 1 on the nearer (top) side"
        );
        assert_eq!((x1 - x0 + 1) * (y1 - y0 + 1), 20);
    }

    #[test]
    fn padding_that_would_cross_a_pole_goes_to_the_other_side() {
        // A 256px-tall view whose top sits at row 0: nothing above the pole, so
        // the padding row goes below instead of being clamped away.
        let (_, _, y0, y1) = visible_tile_range(8.0, 0.5, 256.0, 256.0, 1.0, 16);
        assert_eq!((y0, y1), (0, 1));
    }

    #[test]
    fn wrap_tile_x_wraps_both_directions() {
        // rem_euclid semantics: west of the antimeridian wraps to the east side.
        assert_eq!(wrap_tile_x(-1, 4), 3);
        assert_eq!(wrap_tile_x(0, 4), 0);
        assert_eq!(wrap_tile_x(3, 4), 3);
        assert_eq!(wrap_tile_x(4, 4), 0);
        assert_eq!(wrap_tile_x(-5, 4), 3);
        // Single-tile world: every column resolves to the one tile.
        assert_eq!(wrap_tile_x(7, 1), 0);
        assert_eq!(wrap_tile_x(-3, 1), 0);
    }

    #[test]
    fn tile_range_y_clamps_but_x_wraps_at_zoom0() {
        // zoom 0 → tile_count 1. y stays pinned to row 0 (no data past the
        // poles); x is unclamped (the column over-scans to fill the width) but
        // every column wraps to the single tile.
        let (x0, x1, y0, y1) = visible_tile_range(0.5, 0.5, 256.0, 256.0, 1.0, 1);
        assert_eq!((y0, y1), (0, 0));
        for x in x0..=x1 {
            assert_eq!(wrap_tile_x(x, 1), 0);
        }
    }

    #[test]
    fn tile_range_widens_with_viewport() {
        let (nx0, nx1, ..) = visible_tile_range(8.0, 8.0, 512.0, 512.0, 1.0, 16);
        let (wx0, wx1, ..) = visible_tile_range(8.0, 8.0, 1024.0, 512.0, 1.0, 16);
        assert!(
            (wx1 - wx0) > (nx1 - nx0),
            "a wider viewport must request more columns"
        );
    }

    #[test]
    fn tile_range_clamps_y_but_wraps_x_at_edges() {
        // y is clamped to the valid band at both poles (no over-scan past the
        // Web-Mercator edges)…
        let (x0, _, y0, _) = visible_tile_range(0.0, 0.0, 512.0, 512.0, 1.0, 16);
        assert!(y0 >= 0);
        // Centred half a tile in from the east edge so the view genuinely crosses
        // the antimeridian (a view ENDING exactly on it touches no further column).
        let (_, x1, _, y1) = visible_tile_range(15.5, 15.0, 512.0, 512.0, 1.0, 16);
        assert!(y1 <= 15);
        // …but x is unclamped so the world wraps: a west-edge viewport over-scans
        // into negative columns and an east-edge one past tile_count-1; both wrap
        // back into 0..tile_count via wrap_tile_x.
        assert!(
            x0 < 0,
            "west-edge viewport should over-scan into wrapped columns"
        );
        assert!(
            x1 > 15,
            "east-edge viewport should over-scan into wrapped columns"
        );
        assert_eq!(wrap_tile_x(x0, 16), x0.rem_euclid(16) as u32);
        assert_eq!(wrap_tile_x(x1, 16), x1.rem_euclid(16) as u32);
    }

    fn test_cache() -> MapTileCache {
        let layer = MapTileLayer {
            url_template: AzString::from("{z}/{x}/{y}"),
            min_zoom: 0,
            max_zoom: 19,
            attribution: AzString::from(""),
            style_css: AzString::from(""),
            theme: MapTheme::System,
        };
        let viewport = MapViewport {
            centre_lat_deg: 0.0,
            centre_lon_deg: 0.0,
            zoom: 4.0,
            bearing_deg: 0.0,
            pitch_deg: 0.0,
        };
        MapTileCache::new(layer, viewport)
    }

    #[test]
    fn prune_evicts_distant_tiles_keeps_near_and_inflight() {
        let mut cache = test_cache();
        // Centre at z4 is tile (8, 8). Fill a big z4 grid (Ready) — far more than
        // the 192 cap — plus a near Pending tile and a near Ready tile.
        for x in 0..20u32 {
            for y in 0..20u32 {
                cache.insert_tile(
                    MapTileId { z: 4, x, y },
                    TileEntry::Ready {
                        svg: AzString::from("<svg/>"),
                    },
                );
            }
        }
        // A near, in-flight tile (must NEVER be evicted).
        cache.insert_tile(MapTileId { z: 4, x: 8, y: 8 }, TileEntry::Pending);
        // A near, ready tile (should survive — low distance score).
        cache.insert_tile(
            MapTileId { z: 4, x: 9, y: 8 },
            TileEntry::Ready {
                svg: AzString::from("<svg/>"),
            },
        );
        // A very far ready tile (should be evicted first).
        cache.insert_tile(
            MapTileId { z: 4, x: 0, y: 0 },
            TileEntry::Ready {
                svg: AzString::from("<svg/>"),
            },
        );

        assert!(cache.tiles.len() > 192, "precondition: over the cap");
        cache.prune_distant_tiles();

        assert!(
            cache.tiles.len() <= 192,
            "cache must be bounded after prune"
        );
        // In-flight tile survives.
        assert!(matches!(
            cache.tile_entry(MapTileId { z: 4, x: 8, y: 8 }),
            Some(TileEntry::Pending)
        ));
        // Near tile survives; the corner tile is gone.
        assert!(cache.tile_entry(MapTileId { z: 4, x: 9, y: 8 }).is_some());
        assert!(cache.tile_entry(MapTileId { z: 4, x: 0, y: 0 }).is_none());
    }

    #[test]
    fn prune_is_noop_under_cap() {
        let mut cache = test_cache();
        for x in 0..4u32 {
            cache.insert_tile(
                MapTileId { z: 4, x, y: 8 },
                TileEntry::Ready {
                    svg: AzString::from("<svg/>"),
                },
            );
        }
        cache.prune_distant_tiles();
        assert_eq!(cache.tiles.len(), 4, "under the cap → nothing evicted");
    }
}

// ────────── Adversarial autotest coverage ────────────────────────────
//
// Boundary / malformed / overflow probes for the widget's pure numeric core,
// its builders, and its callback surface. Everything here is deliberately fed
// values a real app can produce (a zero-size container, a NaN viewport, a
// tile id past the antimeridian, a garbage tile payload) and asserts the
// function *contains* them rather than panicking.
#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::float_cmp,
    clippy::too_many_lines,
    clippy::unreadable_literal
)]
mod autotest_generated {
    use std::sync::{Arc, Mutex};

    use azul_core::{
        callbacks::{HidpiAdjustedBounds, VirtualViewCallbackReason},
        dom::{DomId, DomNodeId},
        geom::{LogicalPosition, LogicalSize, OptionLogicalPosition},
        gl::OptionGlContextPtr,
        hit_test::ScrollPosition,
        resources::{DpiScaleFactor, ImageCache, RendererResources},
        styled_dom::NodeHierarchyItemId,
        task::ThreadReceiver,
        window::{MonitorVec, RawWindowHandle, DarkLightMode},
    };
    use azul_css::system::SystemStyle;
    use rust_fontconfig::FcFontCache;

    use super::*;
    #[cfg(feature = "icu")]
    use crate::icu::IcuLocalizerHandle;
    use crate::{
        callbacks::{CallbackChange, CallbackInfoRefData, ExternalSystemCallbacks},
        thread::{ThreadCallback, ThreadCallbackType, ThreadSender},
        window::LayoutWindow,
        window_state::FullWindowState,
    };

    // ------------------------------------------------------------------
    // Helpers
    // ------------------------------------------------------------------

    fn close(a: f64, b: f64, eps: f64) {
        assert!((a - b).abs() <= eps, "expected {a} ≈ {b} (within {eps})");
    }

    pub(super) fn layer_zoom(min_zoom: u8, max_zoom: u8) -> MapTileLayer {
        MapTileLayer {
            url_template: AzString::from("https://tiles.invalid/{z}/{x}/{y}.pbf"),
            min_zoom,
            max_zoom,
            attribution: AzString::from("attr"),
            style_css: AzString::from(""),
            theme: MapTheme::System,
        }
    }

    pub(super) fn view(lat: f64, lon: f64, zoom: f32) -> MapViewport {
        MapViewport {
            centre_lat_deg: lat,
            centre_lon_deg: lon,
            zoom,
            bearing_deg: 0.0,
            pitch_deg: 0.0,
        }
    }

    pub(super) fn cache_at(lat: f64, lon: f64, zoom: f32) -> MapTileCache {
        MapTileCache::new(layer_zoom(0, 19), view(lat, lon, zoom))
    }

    /// Records everything the widget's user hooks are handed.
    #[derive(Default)]
    struct HookLog {
        viewports: Vec<MapViewport>,
        coords: Vec<MapLatLon>,
    }

    extern "C" fn record_viewport(
        mut data: RefAny,
        _: CallbackInfo,
        viewport: MapViewport,
    ) -> Update {
        if let Some(mut log) = data.downcast_mut::<HookLog>() {
            log.viewports.push(viewport);
        }
        Update::DoNothing
    }

    extern "C" fn record_pin(mut data: RefAny, _: CallbackInfo, coord: MapLatLon) -> Update {
        if let Some(mut log) = data.downcast_mut::<HookLog>() {
            log.coords.push(coord);
        }
        Update::RefreshDom
    }

    /// A worker that returns immediately - enough to exercise the spawn path
    /// without any I/O.
    extern "C" fn noop_worker(_: RefAny, _: ThreadSender, _: ThreadReceiver) {}
    extern "C" fn other_noop_worker(_: RefAny, _: ThreadSender, _: ThreadReceiver) {}

    fn hook_log(data: &mut RefAny) -> (usize, usize) {
        let log = data
            .downcast_ref::<HookLog>()
            .expect("payload must still be a HookLog");
        (log.viewports.len(), log.coords.len())
    }

    /// Runs `f` against a real `CallbackInfo` over an empty `LayoutWindow`,
    /// with `cursor` reported as the cursor position relative to the hit node.
    /// Returns `f`'s value plus every `CallbackChange` the callback recorded.
    pub(super) fn with_callback_info_at<R>(
        cursor: OptionLogicalPosition,
        f: impl FnOnce(CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        with_prepared_callback_info_at(cursor, |_| {}, f)
    }

    /// [`with_callback_info_at`], with `prepare` run on the window first (a
    /// gesture injected into its gesture manager, say).
    fn with_prepared_callback_info_at<R>(
        cursor: OptionLogicalPosition,
        prepare: impl FnOnce(&mut LayoutWindow),
        f: impl FnOnce(CallbackInfo) -> R,
    ) -> (R, Vec<CallbackChange>) {
        let mut layout_window =
            LayoutWindow::new(FcFontCache::default()).expect("LayoutWindow::new failed");
        prepare(&mut layout_window);
        let renderer_resources = RendererResources::default();
        let previous_window_state: Option<FullWindowState> = None;
        let current_window_state = FullWindowState::default();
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
            system_style: Arc::new(SystemStyle::default()),
            monitors: Arc::new(Mutex::new(MonitorVec::from_const_slice(&[]))),
            #[cfg(feature = "icu")]
            icu_localizer: IcuLocalizerHandle::default(),
            ctx: core::cell::RefCell::new(OptionRefAny::None),
        };

        let changes: Arc<Mutex<Vec<CallbackChange>>> = Arc::new(Mutex::new(Vec::new()));
        let info = CallbackInfo::new(
            &ref_data,
            &changes,
            DomNodeId {
                dom: DomId::ROOT_ID,
                node: NodeHierarchyItemId::NONE,
            },
            cursor,
            OptionLogicalPosition::None,
        );

        let out = f(info);
        let recorded = core::mem::take(&mut *changes.lock().expect("change log poisoned"));
        (out, recorded)
    }

    fn with_callback_info<R>(f: impl FnOnce(CallbackInfo) -> R) -> (R, Vec<CallbackChange>) {
        with_callback_info_at(OptionLogicalPosition::None, f)
    }

    pub(super) fn cursor_at(x: f32, y: f32) -> OptionLogicalPosition {
        OptionLogicalPosition::Some(LogicalPosition::new(x, y))
    }

    /// Runs `f` against a `VirtualViewCallbackInfo` reporting `w x h` bounds.
    pub(super) fn with_virtual_view_info<R>(
        w: f32,
        h: f32,
        f: impl FnOnce(VirtualViewCallbackInfo) -> R,
    ) -> R {
        let fonts = FcFontCache::default();
        let images = ImageCache::default();
        let size = LogicalSize::new(w, h);
        let info = VirtualViewCallbackInfo::new(
            VirtualViewCallbackReason::InitialRender,
            &fonts,
            &images,
            DarkLightMode::Light,
            azul_core::window::WindowFrame::Normal,
            HidpiAdjustedBounds {
                logical_size: size,
                hidpi_factor: DpiScaleFactor::new(1.0),
            },
            azul_core::geom::LogicalRect::new(LogicalPosition::zero(), size),
            azul_core::geom::LogicalRect::new(LogicalPosition::zero(), size),
            LogicalPosition::zero(),
        );
        f(info)
    }

    /// How many nodes the tile grid holds (the view's first child; the
    /// markers' pane follows it).
    fn rendered_child_count(ret: &VirtualViewReturn) -> Option<usize> {
        match &ret.dom {
            OptionDom::Some(view) => Some(
                view.children
                    .as_slice()
                    .first()
                    .map_or(0, |grid| grid.children.as_slice().len()),
            ),
            OptionDom::None => None,
        }
    }

    // ==================================================================
    // wrap_lon  (numeric)
    // ==================================================================

    #[test]
    fn wrap_lon_zero_and_negative_zero_are_zero() {
        assert_eq!(wrap_lon(0.0), 0.0);
        assert_eq!(wrap_lon(-0.0), 0.0);
    }

    #[test]
    fn wrap_lon_nan_and_infinities_are_nan_not_panic() {
        // `rem_euclid` on a non-finite dividend is NaN (fmod(inf, x) == NaN);
        // the documented, non-panicking outcome.
        assert!(wrap_lon(f64::NAN).is_nan());
        assert!(wrap_lon(f64::INFINITY).is_nan());
        assert!(wrap_lon(f64::NEG_INFINITY).is_nan());
    }

    #[test]
    fn wrap_lon_extreme_finite_inputs_stay_bounded_and_finite() {
        for raw in [
            f64::MAX,
            f64::MIN,
            f64::MIN_POSITIVE,
            -f64::MIN_POSITIVE,
            1.0e300,
            -1.0e300,
            1.0e18,
            -1.0e18,
            360.0 * 1.0e9,
        ] {
            let w = wrap_lon(raw);
            assert!(w.is_finite(), "{raw} → {w} is not finite");
            assert!((-180.0..=180.0).contains(&w), "{raw} → {w} out of range");
        }
    }

    #[test]
    fn wrap_lon_is_idempotent_on_representative_inputs() {
        for (raw, expected) in [
            (0.0_f64, 0.0_f64),
            (45.0, 45.0),
            (-45.0, -45.0),
            (181.0, -179.0),
            (-181.0, 179.0),
            (720.0, 0.0),
            (-720.0, 0.0),
            (1.0e6, -80.0),
        ] {
            let once = wrap_lon(raw);
            close(once, expected, 1e-9);
            close(wrap_lon(once), once, 1e-9);
        }
    }

    // ==================================================================
    // lon_to_tile_x / tile_x_to_lon  (numeric)
    // ==================================================================

    #[test]
    fn lon_to_tile_x_zero_tile_count_collapses_to_zero() {
        for lon in [-180.0, -1.0, 0.0, 1.0, 180.0] {
            assert_eq!(lon_to_tile_x(lon, 0.0), 0.0, "lon {lon} at tile_count 0");
        }
    }

    #[test]
    fn lon_to_tile_x_nan_inf_are_defined_not_panics() {
        assert!(lon_to_tile_x(f64::NAN, 4.0).is_nan());
        assert!(lon_to_tile_x(0.0, f64::NAN).is_nan());
        assert_eq!(lon_to_tile_x(f64::INFINITY, 4.0), f64::INFINITY);
        assert_eq!(lon_to_tile_x(f64::NEG_INFINITY, 4.0), f64::NEG_INFINITY);
        // inf * 0 is the one genuinely undefined product → NaN, not a panic.
        assert!(lon_to_tile_x(f64::INFINITY, 0.0).is_nan());
    }

    #[test]
    fn lon_to_tile_x_is_monotonic_and_saturates_on_huge_counts() {
        let mut prev = f64::NEG_INFINITY;
        for lon in [-180.0, -90.0, -0.5, 0.0, 0.5, 90.0, 180.0] {
            let x = lon_to_tile_x(lon, 256.0);
            assert!(x > prev, "lon_to_tile_x must increase with longitude");
            prev = x;
        }
        assert_eq!(lon_to_tile_x(180.0, f64::MAX), f64::MAX);
        assert!(lon_to_tile_x(180.0, f64::INFINITY).is_infinite());
    }

    #[test]
    fn tile_x_to_lon_degenerate_tile_counts_do_not_panic() {
        // 0/0 is the only NaN; a non-zero column over a zero-wide world is +inf.
        assert!(tile_x_to_lon(0.0, 0.0).is_nan());
        assert!(tile_x_to_lon(1.0, 0.0).is_infinite());
        assert!(tile_x_to_lon(f64::NAN, 4.0).is_nan());
        assert!(tile_x_to_lon(f64::MAX, f64::MIN_POSITIVE).is_infinite());
    }

    #[test]
    fn lon_tile_x_round_trips_across_zooms_and_edges() {
        for z in [0u32, 1, 5, 14, 22] {
            let tc = f64::from(1u32 << z);
            for lon in [-180.0, -179.999, -122.4194, 0.0, 0.1, 151.2093, 180.0] {
                let x = lon_to_tile_x(lon, tc);
                close(tile_x_to_lon(x, tc), lon, 1e-9);
            }
        }
    }

    // ==================================================================
    // lat_to_tile_y / tile_y_to_lat  (numeric)
    // ==================================================================

    #[test]
    fn lat_to_tile_y_inside_the_mercator_band_is_finite_and_ordered() {
        let tc = 256.0;
        let mut prev = f64::NEG_INFINITY;
        // y grows southward, so iterate north → south and expect a rise.
        for lat in [85.0, 60.0, 30.0, 0.0, -30.0, -60.0, -85.0] {
            let y = lat_to_tile_y(lat, tc);
            assert!(y.is_finite(), "lat {lat} → {y}");
            assert!((0.0..=tc).contains(&y), "lat {lat} → {y} outside the grid");
            assert!(y > prev, "tile-y must increase as latitude decreases");
            prev = y;
        }
    }

    #[test]
    fn lat_to_tile_y_nan_and_infinite_latitudes_are_nan() {
        assert!(lat_to_tile_y(f64::NAN, 4.0).is_nan());
        // tan(±inf) is NaN, so the whole Mercator term degrades to NaN.
        assert!(lat_to_tile_y(f64::INFINITY, 4.0).is_nan());
        assert!(lat_to_tile_y(f64::NEG_INFINITY, 4.0).is_nan());
        assert!(lat_to_tile_y(0.0, f64::NAN).is_nan());
    }

    #[test]
    fn lat_to_tile_y_past_the_poles_does_not_panic() {
        // Beyond ±85.05° the projection is undefined; assert only that every
        // one of these returns (reaching the length check means no panic).
        let outs: Vec<f64> = [90.0, -90.0, 89.9999, -89.9999, 180.0, -180.0, 1.0e9]
            .iter()
            .map(|lat| lat_to_tile_y(*lat, 4.0))
            .collect();
        assert_eq!(outs.len(), 7);
    }

    #[test]
    fn tile_y_to_lat_saturates_at_the_poles_for_out_of_range_rows() {
        for (y, expected) in [(-1.0e9_f64, 90.0_f64), (1.0e9, -90.0)] {
            let lat = tile_y_to_lat(y, 4.0);
            close(lat, expected, 1e-9);
        }
        // No finite row can ever escape ±90°.
        for y in [-1.0e300, -1000.0, -1.0, 0.0, 2.0, 1000.0, 1.0e300] {
            let lat = tile_y_to_lat(y, 4.0);
            assert!(
                (-90.0 - 1e-9..=90.0 + 1e-9).contains(&lat),
                "row {y} → {lat} outside ±90"
            );
        }
    }

    #[test]
    fn tile_y_to_lat_degenerate_tile_counts_do_not_panic() {
        assert!(tile_y_to_lat(0.0, 0.0).is_nan()); // 0/0
        close(tile_y_to_lat(1.0, 0.0), -90.0, 1e-9); // +inf rows south
        assert!(tile_y_to_lat(f64::NAN, 4.0).is_nan());
    }

    #[test]
    fn lat_tile_y_round_trips_at_the_mercator_edges() {
        for z in [0u32, 3, 14, 22] {
            let tc = f64::from(1u32 << z);
            for lat in [-85.05, -45.0, -0.0001, 0.0, 0.0001, 45.0, 85.05] {
                let y = lat_to_tile_y(lat, tc);
                close(tile_y_to_lat(y, tc), lat, 1e-6);
            }
        }
    }

    // ==================================================================
    // pan_viewport  (numeric)
    // ==================================================================

    #[test]
    fn pan_viewport_nan_inputs_propagate_without_panicking() {
        let (lon, lat) = pan_viewport(f64::NAN, 0.0, 2.0, 10.0, 10.0);
        assert!(lat.is_nan(), "NaN centre latitude must stay NaN, got {lat}");
        assert!(lon.is_nan() || (-180.0..=180.0).contains(&lon));

        let (lon, _) = pan_viewport(0.0, f64::NAN, 2.0, 10.0, 10.0);
        assert!(lon.is_nan());

        let (lon, lat) = pan_viewport(0.0, 0.0, 2.0, f64::NAN, f64::NAN);
        assert!(lon.is_nan() && lat.is_nan());
    }

    #[test]
    fn pan_viewport_infinite_zoom_is_a_no_op() {
        // world_px = inf → every pixel delta maps to a zero angular delta.
        let (lon, lat) = pan_viewport(37.0, -122.0, f64::INFINITY, 1.0e6, -1.0e6);
        close(lon, -122.0, 1e-9);
        close(lat, 37.0, 1e-9);
    }

    #[test]
    fn pan_viewport_negative_infinite_zoom_saturates_latitude_not_panics() {
        // world_px underflows to 0 → the longitude delta is ±inf (→ NaN through
        // wrap_lon) and the latitude delta saturates against the ±85 clamp.
        let (lon, lat) = pan_viewport(0.0, 0.0, f64::NEG_INFINITY, 100.0, 100.0);
        assert!(lon.is_nan(), "expected NaN longitude, got {lon}");
        close(lat, 85.0, 1e-9);
        let (_, lat_south) = pan_viewport(0.0, 0.0, f64::NEG_INFINITY, 0.0, -100.0);
        close(lat_south, -85.0, 1e-9);
    }

    #[test]
    fn pan_viewport_extreme_pixel_deltas_stay_inside_the_world() {
        for dx in [-1.0e18_f64, -1.0e9, -1.0, 0.0, 1.0, 1.0e9, 1.0e18] {
            for dy in [-1.0e18_f64, 0.0, 1.0e18] {
                let (lon, lat) = pan_viewport(37.0, -122.0, 0.0, dx, dy);
                assert!(lon.is_finite(), "dx {dx} dy {dy} → lon {lon}");
                assert!((-180.0..=180.0).contains(&lon), "lon {lon} out of range");
                assert!((-85.0..=85.0).contains(&lat), "lat {lat} out of range");
            }
        }
    }

    #[test]
    fn pan_viewport_zero_zoom_and_zero_delta_is_the_identity() {
        let (lon, lat) = pan_viewport(0.0, 0.0, 0.0, 0.0, 0.0);
        assert_eq!((lon, lat), (0.0, 0.0));
    }

    #[test]
    fn pan_viewport_latitude_step_shrinks_towards_the_poles() {
        // d_lat carries a cos(lat) factor, so the same drag moves less near a pole.
        let (_, at_equator) = pan_viewport(0.0, 0.0, 2.0, 0.0, 100.0);
        let (_, at_80) = pan_viewport(80.0, 0.0, 2.0, 0.0, 100.0);
        assert!(
            (at_80 - 80.0).abs() < at_equator.abs(),
            "pole-adjacent pan {at_80} must move less than equatorial {at_equator}"
        );
    }

    // ==================================================================
    // MapWidget::latlon_at_px / px_at_latlon  (numeric)
    // ==================================================================

    #[test]
    fn latlon_at_px_centre_pixel_is_the_viewport_centre() {
        let viewport = view(51.5074, -0.1278, 11.0);
        let container = LogicalSize::new(800.0, 600.0);
        let coord =
            MapWidget::latlon_at_px(viewport, LogicalPosition::new(400.0, 300.0), container);
        close(coord.lat_deg, 51.5074, 1e-9);
        close(coord.lon_deg, -0.1278, 1e-9);
    }

    #[test]
    fn latlon_at_px_result_is_always_clamped_or_nan() {
        let container = LogicalSize::new(800.0, 600.0);
        for zoom in [0.0_f32, 2.0, 11.0, 22.0] {
            for px in [
                LogicalPosition::new(0.0, 0.0),
                LogicalPosition::new(-1.0e9, -1.0e9),
                LogicalPosition::new(1.0e9, 1.0e9),
                LogicalPosition::new(f32::MAX, f32::MIN),
            ] {
                let c = MapWidget::latlon_at_px(view(0.0, 0.0, zoom), px, container);
                assert!(
                    (-180.0..=180.0).contains(&c.lon_deg),
                    "zoom {zoom} px {px:?} → lon {}",
                    c.lon_deg
                );
                assert!(
                    (-85.0..=85.0).contains(&c.lat_deg),
                    "zoom {zoom} px {px:?} → lat {}",
                    c.lat_deg
                );
            }
        }
    }

    #[test]
    fn latlon_at_px_non_finite_zoom_does_not_panic() {
        let container = LogicalSize::new(800.0, 600.0);
        let px = LogicalPosition::new(10.0, 10.0);
        // +inf zoom → infinitely large world → the centre pixel wins.
        let c = MapWidget::latlon_at_px(view(0.0, 0.0, f32::INFINITY), px, container);
        close(c.lon_deg, 0.0, 1e-9);
        close(c.lat_deg, 0.0, 1e-9);
        // -inf zoom → zero-size world → the clamp saturates instead of overflowing.
        let c = MapWidget::latlon_at_px(view(0.0, 0.0, f32::NEG_INFINITY), px, container);
        assert!((-180.0..=180.0).contains(&c.lon_deg));
        assert!((-85.0..=85.0).contains(&c.lat_deg));
        // NaN zoom → NaN out, never a panic.
        let c = MapWidget::latlon_at_px(view(0.0, 0.0, f32::NAN), px, container);
        assert!(c.lon_deg.is_nan() && c.lat_deg.is_nan());
    }

    #[test]
    fn latlon_at_px_zero_sized_container_is_still_defined() {
        let c = MapWidget::latlon_at_px(
            view(10.0, 20.0, 4.0),
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(0.0, 0.0),
        );
        close(c.lat_deg, 10.0, 1e-9);
        close(c.lon_deg, 20.0, 1e-9);
    }

    #[test]
    fn px_at_latlon_centre_coord_is_the_container_centre() {
        let viewport = view(37.7749, -122.4194, 12.0);
        let container = LogicalSize::new(1024.0, 768.0);
        let p = MapWidget::px_at_latlon(
            viewport,
            MapLatLon {
                lat_deg: viewport.centre_lat_deg,
                lon_deg: viewport.centre_lon_deg,
            },
            container,
        );
        close(f64::from(p.x), 512.0, 1e-3);
        close(f64::from(p.y), 384.0, 1e-3);
    }

    #[test]
    fn px_at_latlon_saturates_instead_of_overflowing_f32() {
        // world = 256 * 2^f32::MAX overflows to +inf; the f64→f32 cast must
        // saturate (Rust's `as` is saturating) rather than trap.
        let container = LogicalSize::new(800.0, 600.0);
        let p = MapWidget::px_at_latlon(
            view(0.0, 0.0, f32::MAX),
            MapLatLon {
                lat_deg: 10.0,
                lon_deg: 10.0,
            },
            container,
        );
        assert!(!p.x.is_finite(), "expected a saturated x, got {}", p.x);
        assert!(!p.y.is_finite(), "expected a saturated y, got {}", p.y);
    }

    #[test]
    fn px_at_latlon_at_a_pole_centre_does_not_panic() {
        // cos(90°) is ~6e-17, not exactly 0 — the division is huge but finite.
        let container = LogicalSize::new(800.0, 600.0);
        let p = MapWidget::px_at_latlon(
            view(90.0, 0.0, 2.0),
            MapLatLon {
                lat_deg: 0.0,
                lon_deg: 0.0,
            },
            container,
        );
        assert!(p.x.is_finite(), "x should stay finite, got {}", p.x);
        assert!(
            !p.y.is_nan(),
            "y must be a number or an infinity, got {}",
            p.y
        );
    }

    #[test]
    fn projection_px_round_trips_within_the_clamped_band() {
        let container = LogicalSize::new(800.0, 600.0);
        for zoom in [2.0_f32, 8.0, 14.0] {
            let viewport = view(37.7749, -122.4194, zoom);
            for (dlat, dlon) in [(0.0, 0.0), (0.01, 0.02), (-0.03, 0.04)] {
                let coord = MapLatLon {
                    lat_deg: viewport.centre_lat_deg + dlat,
                    lon_deg: viewport.centre_lon_deg + dlon,
                };
                let px = MapWidget::px_at_latlon(viewport, coord, container);
                let back = MapWidget::latlon_at_px(viewport, px, container);
                close(back.lat_deg, coord.lat_deg, 1e-4);
                close(back.lon_deg, coord.lon_deg, 1e-4);
            }
        }
    }

    // ==================================================================
    // visible_tile_range  (numeric)
    // ==================================================================

    #[test]
    fn visible_tile_range_zero_zoom_scale_saturates_to_the_i32_extremes() {
        // tile_px = 0 → the half-extent is +inf → the floor/ceil casts saturate.
        // x is unclamped (world wrap), so the caller receives the FULL i32 span.
        let (x0, x1, y0, y1) = visible_tile_range(8.0, 8.0, 800.0, 600.0, 0.0, 16);
        assert_eq!((x0, x1), (i32::MIN, i32::MAX));
        assert_eq!((y0, y1), (0, 15));
    }

    #[test]
    fn visible_tile_range_infinite_dimensions_saturate_the_same_way() {
        let (x0, x1, y0, y1) = visible_tile_range(8.0, 8.0, f32::INFINITY, f32::INFINITY, 1.0, 16);
        assert_eq!((x0, x1), (i32::MIN, i32::MAX));
        assert_eq!((y0, y1), (0, 15));
    }

    #[test]
    fn visible_tile_range_nan_inputs_collapse_to_a_single_cell() {
        // `NaN as i32` is 0 in Rust (saturating cast), so a non-finite viewport
        // degenerates to the (0,0) cell instead of an unbounded loop.
        assert_eq!(
            visible_tile_range(8.0, 8.0, f32::NAN, f32::NAN, 1.0, 16),
            (0, 0, 0, 0)
        );
        assert_eq!(
            visible_tile_range(f32::NAN, f32::NAN, 512.0, 512.0, 1.0, 16),
            (0, 0, 0, 0)
        );
        assert_eq!(
            visible_tile_range(8.0, 8.0, 512.0, 512.0, f32::NAN, 16),
            (0, 0, 0, 0)
        );
    }

    #[test]
    fn visible_tile_range_negative_dimensions_are_taken_absolutely() {
        let positive = visible_tile_range(8.0, 8.0, 512.0, 384.0, 1.0, 16);
        let negative = visible_tile_range(8.0, 8.0, -512.0, -384.0, 1.0, 16);
        assert_eq!(positive, negative);
    }

    #[test]
    fn visible_tile_range_zero_tile_count_yields_an_empty_row_span() {
        // max_idx = -1, so y_min (>= 0) is above y_max — the caller's
        // `for y in y_min..=y_max` loop body never runs. No tiles, no panic.
        let (_, _, y0, y1) = visible_tile_range(0.0, 0.0, 512.0, 512.0, 1.0, 0);
        assert!(y0 > y1, "expected an empty row span, got {y0}..={y1}");
    }

    #[test]
    fn visible_tile_range_u32_max_tile_count_wraps_to_an_empty_row_span() {
        // `u32::MAX as i32` is -1 → max_idx -2 → again an empty (safe) span.
        let (_, _, y0, y1) = visible_tile_range(0.0, 0.0, 512.0, 512.0, 1.0, u32::MAX);
        assert!(y0 > y1, "expected an empty row span, got {y0}..={y1}");
    }

    #[test]
    fn visible_tile_range_always_pads_by_one_tile() {
        // Even a 1x1-pixel viewport gets one tile of padding per axis. It sits on
        // the corner of tiles 7 and 8, so it touches both; padding makes three.
        let (x0, x1, y0, y1) = visible_tile_range(8.0, 8.0, 1.0, 1.0, 1.0, 16);
        assert_eq!(x1 - x0 + 1, 3, "x span {x0}..={x1}");
        assert_eq!(y1 - y0 + 1, 3, "y span {y0}..={y1}");
    }

    #[test]
    fn visible_tile_range_extreme_zoom_scale_shrinks_to_one_tile_plus_padding() {
        // A gigantic tile_px makes the viewport a point at tile 8's corner: that
        // tile plus one tile of padding per axis.
        let (x0, x1, y0, y1) = visible_tile_range(8.0, 8.0, 800.0, 600.0, f32::MAX, 16);
        assert_eq!((x0, x1), (7, 8));
        assert_eq!((y0, y1), (7, 8));
    }

    // ==================================================================
    // wrap_tile_x  (numeric)
    // ==================================================================

    #[test]
    fn wrap_tile_x_zero_tile_count_is_zero_never_a_division_by_zero() {
        for x in [i32::MIN, -7, -1, 0, 1, 7, i32::MAX] {
            assert_eq!(wrap_tile_x(x, 0), 0, "column {x} at tile_count 0");
        }
    }

    #[test]
    fn wrap_tile_x_extremes_stay_inside_the_band() {
        for tile_count in [1u32, 2, 4, 256, 65_536, 1 << 30, 1 << 31] {
            for x in [i32::MIN, -1_000_000, -1, 0, 1, 1_000_000, i32::MAX] {
                let wrapped = wrap_tile_x(x, tile_count);
                assert!(
                    wrapped < tile_count,
                    "column {x} at tile_count {tile_count} → {wrapped} (out of band)"
                );
            }
        }
    }

    #[test]
    fn wrap_tile_x_matches_rem_euclid_for_realistic_zooms() {
        for z in 0u32..=20 {
            let tile_count = 1u32 << z;
            for x in [i32::MIN, -3, -1, 0, 1, 3, i32::MAX] {
                assert_eq!(
                    wrap_tile_x(x, tile_count),
                    x.rem_euclid(tile_count as i32) as u32
                );
            }
        }
    }

    #[test]
    fn wrap_tile_x_is_periodic_in_tile_count() {
        for tile_count in [1u32, 2, 4, 16, 1024] {
            for x in [-9i32, -1, 0, 1, 9] {
                let shifted = x
                    .checked_add(tile_count as i32)
                    .expect("shift must stay in range");
                assert_eq!(wrap_tile_x(x, tile_count), wrap_tile_x(shifted, tile_count));
            }
        }
    }

    // ==================================================================
    // map_visible_tiles  (numeric)
    // ==================================================================

    #[test]
    fn map_visible_tiles_zero_bounds_still_covers_the_centre() {
        let layer = MapTileLayer::default();
        let tiles = map_visible_tiles(&view(0.0, 0.0, 2.0), LogicalSize::new(0.0, 0.0), &layer);
        assert!(
            !tiles.is_empty(),
            "the one-tile margin must survive 0x0 bounds"
        );
        for t in &tiles {
            assert_eq!(t.z, 2);
            assert!(t.x < 4 && t.y < 4, "tile {t:?} escaped the z2 grid");
        }
    }

    #[test]
    fn map_visible_tiles_non_finite_bounds_degenerate_to_one_tile() {
        let layer = MapTileLayer::default();
        let tiles = map_visible_tiles(
            &view(0.0, 0.0, 2.0),
            LogicalSize::new(f32::NAN, f32::NAN),
            &layer,
        );
        assert_eq!(tiles.len(), 1, "NaN bounds must not enumerate a grid");
    }

    #[test]
    fn map_visible_tiles_nan_zoom_degenerates_to_one_tile() {
        let layer = MapTileLayer::default();
        let tiles = map_visible_tiles(
            &view(0.0, 0.0, f32::NAN),
            LogicalSize::new(800.0, 600.0),
            &layer,
        );
        assert_eq!(tiles.len(), 1);
        assert_eq!(tiles[0].z, 0, "a NaN zoom clamps to the layer minimum");
    }

    #[test]
    fn map_visible_tiles_positive_infinite_zoom_stays_bounded() {
        let layer = MapTileLayer::default();
        let tiles = map_visible_tiles(
            &view(0.0, 0.0, f32::INFINITY),
            LogicalSize::new(800.0, 600.0),
            &layer,
        );
        assert!(!tiles.is_empty());
        assert!(tiles.len() < 64, "+inf zoom produced {} tiles", tiles.len());
        for t in &tiles {
            assert_eq!(t.z, layer.max_zoom, "+inf zoom must clamp to max_zoom");
        }
    }

    #[test]
    fn map_visible_tiles_negative_bounds_match_positive_bounds() {
        let layer = MapTileLayer::default();
        let viewport = view(48.0, 11.0, 6.0);
        let positive = map_visible_tiles(&viewport, LogicalSize::new(640.0, 480.0), &layer);
        let negative = map_visible_tiles(&viewport, LogicalSize::new(-640.0, -480.0), &layer);
        assert_eq!(positive, negative);
    }

    #[test]
    fn map_visible_tiles_ids_always_live_inside_the_grid() {
        for (min_zoom, max_zoom) in [(0u8, 14u8), (3, 5), (0, 0)] {
            let layer = layer_zoom(min_zoom, max_zoom);
            for zoom in [-1.0_f32, 0.0, 2.5, 7.0, 99.0] {
                for (lat, lon) in [(0.0, 0.0), (85.0, 180.0), (-85.0, -180.0), (60.0, 179.99)] {
                    let viewport = view(lat, lon, zoom);
                    let tiles =
                        map_visible_tiles(&viewport, LogicalSize::new(800.0, 600.0), &layer);
                    let expected_z =
                        (zoom.floor() as i32).clamp(i32::from(min_zoom), i32::from(max_zoom)) as u8;
                    let tile_count = 1u32 << u32::from(expected_z);
                    for t in &tiles {
                        assert_eq!(t.z, expected_z, "zoom {zoom} produced z {}", t.z);
                        assert!(t.x < tile_count, "column {} >= {tile_count}", t.x);
                        assert!(t.y < tile_count, "row {} >= {tile_count}", t.y);
                    }
                }
            }
        }
    }

    #[test]
    fn map_visible_tiles_wraps_columns_across_the_antimeridian() {
        // A viewport pinned to +180° over-scans past the east edge; every id
        // must still be a legal column (the wrap), never tile_count or above.
        let layer = layer_zoom(0, 14);
        let tiles = map_visible_tiles(
            &view(0.0, 180.0, 3.0),
            LogicalSize::new(1024.0, 256.0),
            &layer,
        );
        assert!(!tiles.is_empty());
        assert!(
            tiles.iter().any(|t| t.x == 0),
            "panning past +180° must surface the west-edge column"
        );
        for t in &tiles {
            assert!(t.x < 8, "column {} escaped the z3 grid", t.x);
        }
    }

    // ==================================================================
    // MapWidget builders  (constructors)
    // ==================================================================

    #[test]
    fn create_uses_the_given_layer_and_neutral_defaults() {
        let layer = layer_zoom(2, 9);
        let widget = MapWidget::create(layer.clone());
        assert_eq!(widget.layer, layer);
        assert_eq!(widget.viewport, MapViewport::default());
        assert!(
            widget.container_style.as_ref().is_none(),
            "a fresh widget has no opinion on its container style"
        );
        assert!(matches!(
            widget.on_viewport_changed,
            OptionMapViewportChanged::None
        ));
        assert!(matches!(widget.on_pin_tap, OptionMapPinTap::None));
    }

    #[test]
    fn create_accepts_degenerate_layers_without_panicking() {
        // An inverted zoom band and an empty template are nonsense but must
        // still build - the widget validates nothing at construction time.
        let widget = MapWidget::create(MapTileLayer {
            url_template: AzString::from(""),
            min_zoom: 30,
            max_zoom: 0,
            attribution: AzString::from(""),
            style_css: AzString::from(""),
            theme: MapTheme::System,
        });
        assert_eq!(widget.layer.min_zoom, 30);
        assert_eq!(widget.layer.max_zoom, 0);
    }

    #[test]
    fn with_viewport_stores_extreme_values_verbatim() {
        let widget = MapWidget::create(MapTileLayer::default()).with_viewport(view(
            1.0e300,
            -1.0e300,
            f32::MAX,
        ));
        assert_eq!(widget.viewport.centre_lat_deg, 1.0e300);
        assert_eq!(widget.viewport.centre_lon_deg, -1.0e300);
        assert_eq!(widget.viewport.zoom, f32::MAX);

        let widget = MapWidget::create(MapTileLayer::default()).with_viewport(view(
            f64::NAN,
            f64::INFINITY,
            f32::NEG_INFINITY,
        ));
        assert!(widget.viewport.centre_lat_deg.is_nan());
        assert!(widget.viewport.centre_lon_deg.is_infinite());
        assert!(widget.viewport.zoom.is_infinite());
    }

    #[test]
    fn with_viewport_is_last_write_wins() {
        let widget = MapWidget::create(MapTileLayer::default())
            .with_viewport(view(1.0, 2.0, 3.0))
            .with_viewport(view(4.0, 5.0, 6.0));
        assert_eq!(widget.viewport, view(4.0, 5.0, 6.0));
    }

    #[test]
    fn with_container_style_replaces_the_style_vec() {
        let css = CssPropertyWithConditionsVec::parse("width: 100px; height: 50px;");
        let parsed_len = css.as_slice().len();
        assert!(parsed_len > 0, "positive control: the style must parse");
        let widget = MapWidget::create(MapTileLayer::default()).with_container_style(css);
        assert_eq!(
            widget
                .container_style
                .as_ref()
                .expect("the builder stores what it was given")
                .as_slice()
                .len(),
            parsed_len
        );

        // An unparseable style yields an EMPTY vec, and the builder stores that
        // as `Some(empty)` — a real answer ("no properties"), distinct from the
        // `None` a fresh widget carries.
        let widget = MapWidget::create(MapTileLayer::default())
            .with_container_style(CssPropertyWithConditionsVec::parse(""));
        assert!(widget
            .container_style
            .as_ref()
            .expect("an explicit empty style is still an opinion")
            .as_slice()
            .is_empty());
    }

    #[test]
    fn with_container_style_tolerates_garbage_and_unicode() {
        for style in [
            "\u{1F600}: \u{1F600};",
            "   ",
            ";;;;",
            "width",
            "width: ;",
            "}{",
            "color: \u{0301}\u{0301};",
        ] {
            let widget = MapWidget::create(MapTileLayer::default())
                .with_container_style(CssPropertyWithConditionsVec::parse(style));
            // Reaching here means neither the parser nor the builder panicked.
            let _ = widget.container_style.as_ref().map(|c| c.as_slice().len());
        }
    }

    #[test]
    fn with_on_viewport_changed_installs_and_replaces_the_hook() {
        let mut widget = MapWidget::create(MapTileLayer::default()).with_on_viewport_changed(
            RefAny::new(HookLog::default()),
            record_viewport as MapViewportChangedCallbackType,
        );
        assert!(matches!(
            widget.on_viewport_changed,
            OptionMapViewportChanged::Some(_)
        ));
        // Re-setting must overwrite, not accumulate.
        widget.set_on_viewport_changed(
            RefAny::new(HookLog::default()),
            record_viewport as MapViewportChangedCallbackType,
        );
        assert!(matches!(
            widget.on_viewport_changed,
            OptionMapViewportChanged::Some(_)
        ));
        assert!(matches!(widget.on_pin_tap, OptionMapPinTap::None));
    }

    #[test]
    fn with_on_pin_tap_installs_and_replaces_the_hook() {
        let mut widget = MapWidget::create(MapTileLayer::default()).with_on_pin_tap(
            RefAny::new(HookLog::default()),
            record_pin as MapPinTapCallbackType,
        );
        assert!(matches!(widget.on_pin_tap, OptionMapPinTap::Some(_)));
        widget.set_on_pin_tap(
            RefAny::new(HookLog::default()),
            record_pin as MapPinTapCallbackType,
        );
        assert!(matches!(widget.on_pin_tap, OptionMapPinTap::Some(_)));
        assert!(matches!(
            widget.on_viewport_changed,
            OptionMapViewportChanged::None
        ));
    }

    #[test]
    fn builder_chain_order_does_not_matter_for_independent_fields() {
        let layer = layer_zoom(1, 12);
        let viewport = view(10.0, 20.0, 5.0);
        let a = MapWidget::create(layer.clone())
            .with_viewport(viewport)
            .with_container_style(CssPropertyWithConditionsVec::parse("width: 10px;"));
        let b = MapWidget::create(layer)
            .with_container_style(CssPropertyWithConditionsVec::parse("width: 10px;"))
            .with_viewport(viewport);
        assert_eq!(a, b);
    }

    // ==================================================================
    // MapWidget::dom / mount
    // ==================================================================

    #[test]
    fn dom_builds_a_single_virtual_view_child_with_a_dataset() {
        let mut dom = MapWidget::create(MapTileLayer::default())
            .with_viewport(view(0.0, 0.0, 3.0))
            .dom();
        assert_eq!(dom.children.as_slice().len(), 1, "one VirtualView child");
        let dataset = dom
            .root
            .get_dataset_mut()
            .expect("the widget div must carry a MapTileCache dataset");
        let cache = dataset
            .downcast_ref::<MapTileCache>()
            .expect("the dataset must be a MapTileCache");
        assert_eq!(cache.viewport.zoom, 3.0);
        assert!(cache.tiles.is_empty());
        assert!(cache.fetch_callback.is_none(), "dom() wires no worker");
    }

    #[test]
    fn dom_survives_degenerate_viewports_and_layers() {
        for viewport in [
            view(f64::NAN, f64::NAN, f32::NAN),
            view(1.0e300, -1.0e300, f32::INFINITY),
            view(0.0, 0.0, f32::NEG_INFINITY),
        ] {
            let dom = MapWidget::create(layer_zoom(200, 1))
                .with_viewport(viewport)
                .dom();
            assert_eq!(dom.children.as_slice().len(), 1);
        }
    }

    #[test]
    fn dom_with_a_container_style_still_builds_the_grid() {
        let dom = MapWidget::create(MapTileLayer::default())
            .with_container_style(CssPropertyWithConditionsVec::parse(
                "position: relative; width: 320px; height: 240px;",
            ))
            .dom();
        assert_eq!(dom.children.as_slice().len(), 1);
    }

    #[test]
    fn mounting_installs_the_registered_worker_and_building_the_dom_never_does() {
        // The fetcher is a process-wide registration (first one wins), so the
        // test accepts whichever worker is installed.
        let _ = register_map_tile_fetcher(ThreadCallback::new(noop_worker));
        assert!(has_map_tile_fetcher());
        let mut dom = MapWidget::create(MapTileLayer::default()).dom();
        let mut dataset = dom.root.get_dataset_mut().expect("dataset").clone();
        assert!(
            dataset
                .downcast_ref::<MapTileCache>()
                .expect("cache")
                .fetch_callback
                .is_none(),
            "building the Dom only describes the UI"
        );

        with_callback_info(|info| mount_map(&mut dataset, &info));
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        let cb = cache
            .fetch_callback
            .as_ref()
            .expect("mount must install the registered worker");
        assert_eq!(
            cb.cb as usize,
            MAP_TILE_FETCHER.get().expect("registered").cb as usize
        );
        assert_eq!(
            cache.setup,
            MapSetup::new(),
            "without a hook nothing is shared"
        );
    }

    extern "C" fn pooled_setup(_: RefAny, _: CallbackInfo, setup: MapSetup) -> MapSetup {
        setup
            .with_thread_pool(ThreadPool::create(2))
            .with_max_in_flight(8)
    }

    #[test]
    fn the_mount_hook_decides_the_setup_and_a_rebuild_keeps_it() {
        let build = || {
            MapWidget::create(MapTileLayer::default())
                .with_on_mount(RefAny::new(()), pooled_setup as MapMountCallbackType)
                .dom()
        };
        let mut first = build();
        let mut mounted = first.root.get_dataset_mut().expect("dataset").clone();
        with_callback_info(|info| mount_map(&mut mounted, &info));
        let pool = {
            let cache = mounted.downcast_ref::<MapTileCache>().expect("cache");
            assert_eq!(cache.setup.max_in_flight, 8);
            match &cache.setup.thread_pool {
                OptionThreadPool::Some(pool) => pool.clone(),
                OptionThreadPool::None => panic!("the hook's pool must be installed"),
            }
        };

        // A rebuild produces a fresh, never-mounted cache; the merge must keep
        // the mounted one and everything mount put into it.
        let mut second = build();
        let rebuilt = second.root.get_dataset_mut().expect("dataset").clone();
        let mut kept = merge_map_tile_cache(rebuilt, mounted);
        let cache = kept.downcast_ref::<MapTileCache>().expect("cache");
        assert_eq!(cache.setup.max_in_flight, 8);
        assert_eq!(
            cache.setup.thread_pool,
            OptionThreadPool::Some(pool),
            "the same pool, not a new one"
        );
    }

    #[test]
    fn max_in_flight_leaves_room_only_for_fetches_not_already_running() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        assert_eq!(
            spawn_budget(&cache),
            MAX_SPAWN_PER_CALL,
            "no limit: the per-pass cap"
        );

        cache.setup.max_in_flight = 8;
        for x in 0..5 {
            cache.insert_tile(MapTileId { z: 4, x, y: 0 }, TileEntry::Fetching);
        }
        // Queued and finished tiles are not running.
        cache.insert_tile(MapTileId { z: 4, x: 9, y: 0 }, TileEntry::Pending);
        cache.insert_tile(
            MapTileId { z: 4, x: 10, y: 0 },
            TileEntry::Ready {
                svg: AzString::from("<svg/>"),
            },
        );
        assert_eq!(spawn_budget(&cache), 3);

        for x in 0..7 {
            cache.insert_tile(MapTileId { z: 4, x, y: 1 }, TileEntry::Fetching);
        }
        assert_eq!(spawn_budget(&cache), 0, "over the limit starts nothing");
    }

    #[test]
    fn dom_carries_the_user_hooks_into_the_cache() {
        let mut dom = MapWidget::create(MapTileLayer::default())
            .with_on_viewport_changed(
                RefAny::new(HookLog::default()),
                record_viewport as MapViewportChangedCallbackType,
            )
            .with_on_pin_tap(
                RefAny::new(HookLog::default()),
                record_pin as MapPinTapCallbackType,
            )
            .dom();
        let dataset = dom.root.get_dataset_mut().expect("dataset");
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(matches!(
            cache.on_viewport_changed,
            OptionMapViewportChanged::Some(_)
        ));
        assert!(matches!(cache.on_pin_tap, OptionMapPinTap::Some(_)));
    }

    // ==================================================================
    // MapTileCache  (constructor + mutators)
    // ==================================================================

    #[test]
    fn tile_cache_new_starts_empty_and_idle() {
        let cache = MapTileCache::new(layer_zoom(0, 14), view(1.0, 2.0, 3.0));
        assert!(cache.tiles.is_empty());
        assert!(cache.fetch_callback.is_none());
        assert!(cache.drag_anchor.is_none());
        assert!(cache.pinch_anchor.is_none());
        assert!(cache.press_origin.is_none());
        assert_eq!(cache.viewport, view(1.0, 2.0, 3.0));
        assert_eq!(cache.layer.max_zoom, 14);
    }

    #[test]
    fn mark_tile_ready_and_failed_overwrite_each_other() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        let tile = MapTileId { z: 4, x: 8, y: 8 };
        let key = cache.key_at_current_look(tile);
        cache.mark_tile_ready(key, AzString::from("<svg/>"));
        assert!(matches!(
            cache.tile_entry(tile),
            Some(TileEntry::Ready { .. })
        ));
        cache.mark_tile_failed(key, AzString::from("boom"));
        assert!(matches!(
            cache.tile_entry(tile),
            Some(TileEntry::Failed { .. })
        ));
        cache.mark_tile_ready(key, AzString::from(""));
        assert!(matches!(
            cache.tile_entry(tile),
            Some(TileEntry::Ready { .. })
        ));
        assert_eq!(cache.tiles.len(), 1, "the same id must not duplicate");
    }

    #[test]
    fn mark_tile_ready_accepts_empty_unicode_and_huge_payloads() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        let payloads = [
            AzString::from(""),
            AzString::from("\u{1F600}\u{4F60}\u{597D}e\u{0301}"),
            AzString::from("\0\u{FFFD}\r\n\t"),
            AzString::from("x".repeat(1_000_000)),
        ];
        for (i, svg) in payloads.into_iter().enumerate() {
            cache.insert_tile(
                MapTileId {
                    z: 4,
                    x: i as u32,
                    y: 0,
                },
                TileEntry::Ready { svg },
            );
        }
        assert_eq!(cache.tiles.len(), 4);
    }

    #[test]
    fn mark_tile_ready_accepts_out_of_range_tile_ids() {
        // Nothing validates an id at insert time - a bogus id from an FFI
        // caller must land in the map rather than panic.
        let mut cache = cache_at(0.0, 0.0, 4.0);
        for tile in [
            MapTileId { z: 0, x: 0, y: 0 },
            MapTileId {
                z: 31,
                x: u32::MAX,
                y: u32::MAX,
            },
            MapTileId {
                z: 4,
                x: u32::MAX,
                y: 0,
            },
        ] {
            cache.insert_tile(
                tile,
                TileEntry::Failed {
                    error: AzString::from("e"),
                },
            );
        }
        assert_eq!(cache.tiles.len(), 3);
    }

    // ==================================================================
    // MapTileCache::prune_distant_tiles
    // ==================================================================

    fn fill_ready_grid(cache: &mut MapTileCache, z: u8, side: u32) {
        for x in 0..side {
            for y in 0..side {
                cache.insert_tile(
                    MapTileId { z, x, y },
                    TileEntry::Ready {
                        svg: AzString::from("<svg/>"),
                    },
                );
            }
        }
    }

    #[test]
    fn prune_never_evicts_in_flight_tiles_even_far_over_the_cap() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        for x in 0..16u32 {
            for y in 0..16u32 {
                cache.insert_tile(
                    MapTileId { z: 4, x, y },
                    if (x + y) % 2 == 0 {
                        TileEntry::Pending
                    } else {
                        TileEntry::Fetching
                    },
                );
            }
        }
        assert_eq!(cache.tiles.len(), 256);
        cache.prune_distant_tiles();
        assert_eq!(
            cache.tiles.len(),
            256,
            "in-flight tiles are unevictable, so the cap can be exceeded"
        );
    }

    #[test]
    fn prune_with_a_nan_viewport_centre_still_bounds_the_cache() {
        let mut cache = MapTileCache::new(layer_zoom(0, 19), view(f64::NAN, f64::NAN, 4.0));
        fill_ready_grid(&mut cache, 4, 16);
        assert_eq!(cache.tiles.len(), 256);
        // Every score is NaN → `partial_cmp` returns None → the sort falls back
        // to Equal. The eviction count must still be honoured.
        cache.prune_distant_tiles();
        assert_eq!(cache.tiles.len(), 192);
    }

    #[test]
    fn prune_with_non_finite_zoom_clamps_to_the_layer_band() {
        for zoom in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, 1.0e30, -1.0e30] {
            let mut cache = MapTileCache::new(layer_zoom(0, 19), view(0.0, 0.0, zoom));
            fill_ready_grid(&mut cache, 4, 16);
            cache.prune_distant_tiles();
            assert_eq!(
                cache.tiles.len(),
                192,
                "zoom {zoom} must still bound the cache"
            );
        }
    }

    #[test]
    fn prune_is_idempotent_once_under_the_cap() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        fill_ready_grid(&mut cache, 4, 16);
        cache.prune_distant_tiles();
        let first = cache.tiles.len();
        let survivors: Vec<MapTileId> = cache.tiles.keys().map(|k| k.tile).collect();
        cache.prune_distant_tiles();
        assert_eq!(cache.tiles.len(), first);
        assert_eq!(
            cache.tiles.keys().map(|k| k.tile).collect::<Vec<_>>(),
            survivors,
            "a second prune under the cap must change nothing"
        );
    }

    #[test]
    fn prune_drops_the_farthest_tiles_first_across_zoom_levels() {
        // A mixed-zoom cache: same-zoom near tiles must outlive a wrong-zoom
        // tile (the score adds 10_000 per zoom level of mismatch).
        let mut cache = cache_at(0.0, 0.0, 4.0);
        fill_ready_grid(&mut cache, 4, 16);
        let wrong_zoom = MapTileId {
            z: 9,
            x: 256,
            y: 256,
        };
        cache.insert_tile(
            wrong_zoom,
            TileEntry::Ready {
                svg: AzString::from("<svg/>"),
            },
        );
        let near = MapTileId { z: 4, x: 8, y: 8 };
        cache.prune_distant_tiles();
        assert!(cache.tiles.len() <= 192);
        assert!(
            cache.tile_entry(wrong_zoom).is_none(),
            "a zoom-mismatched tile must be evicted before same-zoom neighbours"
        );
        assert!(
            cache.tile_entry(near).is_some(),
            "the centre tile must survive"
        );
    }

    // ==================================================================
    // merge_map_tile_cache
    // ==================================================================

    #[test]
    fn merge_with_a_wrong_typed_new_dataset_returns_the_old_one_intact() {
        let mut old_cache = cache_at(0.0, 0.0, 5.0);
        let tile = MapTileId { z: 5, x: 1, y: 1 };
        old_cache.insert_tile(
            tile,
            TileEntry::Ready {
                svg: AzString::from("<svg/>"),
            },
        );
        let mut merged = merge_map_tile_cache(RefAny::new(0u32), RefAny::new(old_cache));
        let cache = merged.downcast_ref::<MapTileCache>().expect("old cache");
        assert_eq!(
            cache.viewport.zoom, 5.0,
            "no adoption from a bogus new dataset"
        );
        assert!(cache.tile_entry(tile).is_some());
    }

    #[test]
    fn merge_with_a_wrong_typed_old_dataset_returns_it_unchanged() {
        let new_cache = cache_at(0.0, 0.0, 9.0);
        let mut merged = merge_map_tile_cache(RefAny::new(new_cache), RefAny::new(7u64));
        assert!(
            merged.downcast_ref::<MapTileCache>().is_none(),
            "the merge must not fabricate a cache out of a wrong-typed dataset"
        );
        assert_eq!(*merged.downcast_ref::<u64>().expect("u64 payload"), 7);
    }

    #[test]
    fn merge_of_two_aliases_of_one_dataset_does_not_panic() {
        // Both handles share one allocation, so the shared borrow taken for
        // `new_data` blocks the exclusive borrow for `old_data`. The merge must
        // degrade to "no adoption" rather than deadlock or panic.
        let dataset = RefAny::new(cache_at(0.0, 0.0, 5.0));
        let mut merged = merge_map_tile_cache(dataset.clone(), dataset);
        let cache = merged.downcast_ref::<MapTileCache>().expect("cache");
        assert_eq!(cache.viewport.zoom, 5.0);
    }

    #[test]
    fn merge_keeps_what_mount_installed_and_takes_neither_worker_nor_setup_from_a_rebuild() {
        // The mounted cache: worker and setup installed.
        let mut old_cache = cache_at(0.0, 0.0, 5.0);
        old_cache.fetch_callback = Some(ThreadCallback::new(noop_worker));
        old_cache.setup = MapSetup::new().with_max_in_flight(4);
        // A rebuild that (wrongly) carries different ones must not replace them.
        let mut new_cache = cache_at(0.0, 0.0, 6.0);
        new_cache.fetch_callback = Some(ThreadCallback::new(other_noop_worker));
        new_cache.setup = MapSetup::new().with_max_in_flight(9);
        let mut merged = merge_map_tile_cache(RefAny::new(new_cache), RefAny::new(old_cache));
        let cache = merged.downcast_ref::<MapTileCache>().expect("cache");
        let cb = cache.fetch_callback.as_ref().expect("kept worker");
        assert_eq!(cb.cb as usize, noop_worker as ThreadCallbackType as usize);
        assert_eq!(cache.setup.max_in_flight, 4);

        // An unmounted old cache stays unwired until mount runs.
        let old_cache = cache_at(0.0, 0.0, 5.0);
        let mut new_cache = cache_at(0.0, 0.0, 6.0);
        new_cache.fetch_callback = Some(ThreadCallback::new(noop_worker));
        let mut merged = merge_map_tile_cache(RefAny::new(new_cache), RefAny::new(old_cache));
        let cache = merged.downcast_ref::<MapTileCache>().expect("cache");
        assert!(cache.fetch_callback.is_none());
    }

    #[test]
    fn merge_adopts_the_build_layer_and_viewport_even_when_degenerate() {
        let old_cache = MapTileCache::new(layer_zoom(0, 19), view(10.0, 20.0, 5.0));
        let new_cache =
            MapTileCache::new(layer_zoom(3, 7), view(f64::NAN, f64::INFINITY, f32::NAN));
        let mut merged = merge_map_tile_cache(RefAny::new(new_cache), RefAny::new(old_cache));
        let cache = merged.downcast_ref::<MapTileCache>().expect("cache");
        assert!(cache.viewport.centre_lat_deg.is_nan());
        assert!(cache.viewport.zoom.is_nan());
        assert_eq!(cache.layer.min_zoom, 3);
        assert_eq!(cache.layer.max_zoom, 7);
    }

    // ==================================================================
    // build_tile_url  (parser-ish substitution)
    // ==================================================================

    #[test]
    fn build_tile_url_without_placeholders_is_the_identity() {
        let tile = MapTileId { z: 1, x: 2, y: 3 };
        assert_eq!(build_tile_url("", tile), "");
        assert_eq!(
            build_tile_url("https://t.example/fixed", tile),
            "https://t.example/fixed"
        );
        // Unknown placeholders are left verbatim, not eaten.
        assert_eq!(build_tile_url("{q}/{Z}/{ x }", tile), "{q}/{Z}/{ x }");
    }

    #[test]
    fn build_tile_url_substitutes_extreme_tile_ids() {
        let tile = MapTileId {
            z: u8::MAX,
            x: u32::MAX,
            y: 0,
        };
        assert_eq!(build_tile_url("{z}/{x}/{y}", tile), "255/4294967295/0");
    }

    #[test]
    fn build_tile_url_handles_unicode_and_unbalanced_braces() {
        let tile = MapTileId { z: 7, x: 8, y: 9 };
        assert_eq!(
            build_tile_url("\u{1F600}/{z}/\u{4F60}\u{597D}/{y}", tile),
            "\u{1F600}/7/\u{4F60}\u{597D}/9"
        );
        assert_eq!(build_tile_url("{{z}}", tile), "{7}");
        assert_eq!(build_tile_url("{z", tile), "{z");
        assert_eq!(build_tile_url("z}", tile), "z}");
    }

    #[test]
    fn build_tile_url_substitution_is_not_re_scanned() {
        // `{z}` expands to a number, so no expansion can create a new
        // placeholder — but a template that already spells one out must not be
        // touched twice either.
        let tile = MapTileId { z: 1, x: 2, y: 3 };
        assert_eq!(build_tile_url("{z}{x}{y}{z}", tile), "1231");
    }

    #[test]
    fn build_tile_url_extremely_long_template_does_not_hang() {
        let template = "{z}/".repeat(100_000);
        let url = build_tile_url(&template, MapTileId { z: 14, x: 0, y: 0 });
        assert_eq!(url.len(), 100_000 * 3);
        assert!(url.starts_with("14/14/"));
    }

    // ==================================================================
    // svg_string_to_dom  (parser)
    // ==================================================================

    // --- xml + cpurender: the SVG is rasterised into an image node ---

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    const MINIMAL_TILE_SVG: &str =
        r#"<svg viewBox="0 0 16 16"><rect x="0" y="0" width="16" height="16" fill="red"/></svg>"#;

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn svg_raster_valid_minimal_is_the_positive_control() {
        assert!(
            svg_string_to_dom(MINIMAL_TILE_SVG).is_some(),
            "a well-formed <svg> must rasterise into a Dom"
        );
    }

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn svg_raster_empty_whitespace_and_garbage_return_none() {
        for bad in [
            "",
            " ",
            "   \t\n\r ",
            "garbage",
            "<<<>>>",
            "<svg",
            "</svg>",
            "<html><body/></html>",
            "\u{0}\u{1}\u{2}",
        ] {
            assert!(
                svg_string_to_dom(bad).is_none(),
                "{bad:?} must be rejected, not rendered"
            );
        }
    }

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn svg_raster_boundary_numeric_attributes_do_not_panic() {
        for svg in [
            r#"<svg viewBox="0 0 16 16"><rect width="0" height="-0" fill="red"/></svg>"#,
            r#"<svg viewBox="0 0 16 16"><rect width="NaN" height="inf" fill="red"/></svg>"#,
            r#"<svg viewBox="0 0 16 16"><rect width="1e400" height="1e-400" fill="red"/></svg>"#,
            r#"<svg viewBox="0 0 16 16"><rect width="9223372036854775807" height="8"/></svg>"#,
            r#"<svg viewBox="0 0 0 0"><rect width="8" height="8" fill="red"/></svg>"#,
            r#"<svg viewBox="NaN NaN NaN NaN"><rect width="8" height="8" fill="red"/></svg>"#,
        ] {
            // Reaching the next iteration means the rasteriser did not panic.
            let _ = svg_string_to_dom(svg).is_some();
        }
    }

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn svg_raster_unicode_content_does_not_panic() {
        let svg = "<svg viewBox=\"0 0 16 16\"><title>\u{1F600} \u{4F60}\u{597D} e\u{0301} \
                   \u{202E}</title><rect width=\"16\" height=\"16\" fill=\"red\"/></svg>";
        assert!(svg_string_to_dom(svg).is_some());
    }

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn svg_raster_leading_and_trailing_junk_is_deterministic() {
        for svg in [
            "  <svg viewBox=\"0 0 8 8\"><rect width=\"8\" height=\"8\"/></svg>  ",
            "<svg viewBox=\"0 0 8 8\"><rect width=\"8\" height=\"8\"/></svg>;garbage",
            "junk<svg viewBox=\"0 0 8 8\"><rect width=\"8\" height=\"8\"/></svg>",
        ] {
            // Whatever the verdict, it must be stable across calls.
            assert_eq!(
                svg_string_to_dom(svg).is_some(),
                svg_string_to_dom(svg).is_some(),
                "{svg:?} parsed non-deterministically"
            );
        }
    }

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn svg_raster_extremely_long_input_does_not_hang() {
        let svg = alloc::format!(
            "<svg viewBox=\"0 0 8 8\"><desc>{}</desc><rect width=\"8\" height=\"8\" \
             fill=\"red\"/></svg>",
            "a".repeat(1_000_000)
        );
        assert!(svg_string_to_dom(&svg).is_some());
    }

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn svg_raster_deeply_nested_groups_do_not_stack_overflow() {
        // The rasteriser recurses per group; give it a generous stack so a real
        // 2000-deep document is a clean test rather than a crash.
        let ok = std::thread::Builder::new()
            .stack_size(128 * 1024 * 1024)
            .spawn(|| {
                const DEPTH: usize = 2_000;
                let svg = alloc::format!(
                    "<svg viewBox=\"0 0 8 8\">{}<rect width=\"8\" height=\"8\" \
                     fill=\"red\"/>{}</svg>",
                    "<g>".repeat(DEPTH),
                    "</g>".repeat(DEPTH)
                );
                svg_string_to_dom(&svg).is_some()
            })
            .expect("spawn")
            .join()
            .expect("2000-deep nesting must not overflow the stack");
        assert!(ok);
    }

    // --- xml without cpurender: the SVG goes through the XML→DOM path ---

    #[cfg(all(feature = "xml", not(feature = "cpurender")))]
    #[test]
    fn svg_dom_valid_minimal_is_the_positive_control() {
        assert!(svg_string_to_dom("<svg><g/></svg>").is_some());
    }

    #[cfg(all(feature = "xml", not(feature = "cpurender")))]
    #[test]
    fn svg_dom_malformed_markup_returns_none() {
        for bad in ["<<<>>>", "<svg", "</svg>", "<a></b>", "\u{0}\u{1}"] {
            assert!(svg_string_to_dom(bad).is_none(), "{bad:?} must be rejected");
        }
    }

    #[cfg(all(feature = "xml", not(feature = "cpurender")))]
    #[test]
    fn svg_dom_empty_whitespace_and_unicode_do_not_panic() {
        for input in ["", " ", "   \t\n\r ", "\u{1F600}", "e\u{0301}"] {
            assert_eq!(
                svg_string_to_dom(input).is_some(),
                svg_string_to_dom(input).is_some()
            );
        }
    }

    #[cfg(all(feature = "xml", not(feature = "cpurender")))]
    #[test]
    fn svg_dom_extremely_long_input_does_not_hang() {
        let svg = alloc::format!("<svg><desc>{}</desc></svg>", "a".repeat(1_000_000));
        let _ = svg_string_to_dom(&svg).is_some();
    }

    // --- no xml feature: the stub always declines ---

    #[cfg(not(feature = "xml"))]
    #[test]
    fn svg_stub_returns_none_for_every_input() {
        for input in [
            "",
            "   ",
            "<svg/>",
            "<svg><g/></svg>",
            "\u{1F600}",
            "<<<>>>",
        ] {
            assert!(svg_string_to_dom(input).is_none());
        }
        let long = "a".repeat(1_000_000);
        assert!(svg_string_to_dom(&long).is_none());
    }

    // ==================================================================
    // User-hook invocation  (invoke_viewport_changed / invoke_pin_tap)
    // ==================================================================

    #[test]
    fn invoke_viewport_changed_without_a_hook_is_do_nothing() {
        let (update, changes) = with_callback_info(|info| {
            invoke_viewport_changed(&OptionMapViewportChanged::None, &info, view(0.0, 0.0, 2.0))
        });
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    #[test]
    fn invoke_viewport_changed_forwards_even_a_nan_viewport() {
        let mut log = RefAny::new(HookLog::default());
        let hook = OptionMapViewportChanged::Some(MapViewportChanged {
            refany: log.clone(),
            callback: (record_viewport as MapViewportChangedCallbackType).into(),
        });
        let viewport = view(f64::NAN, f64::INFINITY, f32::NAN);
        let (update, _) =
            with_callback_info(|info| invoke_viewport_changed(&hook, &info, viewport));
        assert_eq!(update, Update::DoNothing);
        assert_eq!(hook_log(&mut log), (1, 0));
    }

    extern "C" fn record_viewport_and_refresh(
        mut data: RefAny,
        _: CallbackInfo,
        viewport: MapViewport,
    ) -> Update {
        if let Some(mut log) = data.downcast_mut::<HookLog>() {
            log.viewports.push(viewport);
        }
        Update::RefreshDom
    }

    #[test]
    fn finish_viewport_change_returns_the_hooks_update_and_rerenders_only_without_a_rebuild() {
        // No hook: the handler owes the in-place VirtualView re-render itself.
        // (No marker in an empty window: the re-render falls back to every
        // view, which is what an unlaid-out map has to do.)
        let (update, changes) = with_callback_info(|mut info| {
            finish_viewport_change(
                &OptionMapViewportChanged::None,
                &mut info,
                view(1.0, 2.0, 3.0),
                AzString::from(""),
            )
        });
        assert_eq!(update, Update::DoNothing);
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, CallbackChange::UpdateAllVirtualViews)),
            "without a rebuild the view must be re-rendered in place: {changes:?}"
        );

        // A hook that answers DoNothing: same, plus the hook saw the viewport.
        let mut log = RefAny::new(HookLog::default());
        let hook = OptionMapViewportChanged::Some(MapViewportChanged {
            refany: log.clone(),
            callback: (record_viewport as MapViewportChangedCallbackType).into(),
        });
        let (update, changes) = with_callback_info(|mut info| {
            finish_viewport_change(&hook, &mut info, view(1.0, 2.0, 3.0), AzString::from(""))
        });
        assert_eq!(update, Update::DoNothing);
        assert!(changes
            .iter()
            .any(|c| matches!(c, CallbackChange::UpdateAllVirtualViews)));
        assert_eq!(hook_log(&mut log), (1, 0));

        // A hook that asks for RefreshDom: the handler RETURNS it (the bug:
        // every handler returned DoNothing and the app's readout froze), and
        // does not also queue the in-place re-render — the full path renders.
        let mut log = RefAny::new(HookLog::default());
        let hook = OptionMapViewportChanged::Some(MapViewportChanged {
            refany: log.clone(),
            callback: (record_viewport_and_refresh as MapViewportChangedCallbackType).into(),
        });
        let (update, changes) = with_callback_info(|mut info| {
            finish_viewport_change(&hook, &mut info, view(1.0, 2.0, 3.0), AzString::from(""))
        });
        assert_eq!(
            update,
            Update::RefreshDom,
            "the user's Update must come out of the handler"
        );
        assert!(
            !changes
                .iter()
                .any(|c| matches!(c, CallbackChange::UpdateAllVirtualViews)),
            "a rebuild already re-invokes the view; rendering it twice is waste: {changes:?}"
        );
        assert_eq!(hook_log(&mut log), (1, 0));
    }

    #[test]
    fn invoke_pin_tap_without_a_hook_is_do_nothing() {
        let (update, _) = with_callback_info(|info| {
            invoke_pin_tap(
                &OptionMapPinTap::None,
                &info,
                MapLatLon {
                    lat_deg: 0.0,
                    lon_deg: 0.0,
                },
            )
        });
        assert_eq!(update, Update::DoNothing);
    }

    #[test]
    fn invoke_pin_tap_returns_the_users_update_verbatim() {
        let mut log = RefAny::new(HookLog::default());
        let hook = OptionMapPinTap::Some(MapPinTap {
            refany: log.clone(),
            callback: (record_pin as MapPinTapCallbackType).into(),
        });
        let (update, _) = with_callback_info(|info| {
            invoke_pin_tap(
                &hook,
                &info,
                MapLatLon {
                    lat_deg: f64::NAN,
                    lon_deg: -1.0e300,
                },
            )
        });
        assert_eq!(update, Update::RefreshDom);
        assert_eq!(hook_log(&mut log), (0, 1));
    }

    // ==================================================================
    // Pointer / scroll callbacks
    // ==================================================================

    #[test]
    fn pointer_down_without_a_cursor_is_a_no_op() {
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let (update, _) = with_callback_info(|info| map_on_pointer_down(dataset.clone(), info));
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(cache.drag_anchor.is_none());
        assert!(cache.press_origin.is_none());
    }

    #[test]
    fn pointer_down_records_both_anchors() {
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let (update, _) = with_callback_info_at(cursor_at(120.0, 80.0), |info| {
            map_on_pointer_down(dataset.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        let anchor = cache.drag_anchor.expect("drag anchor");
        let press = cache.press_origin.expect("press origin");
        assert_eq!((anchor.x, anchor.y), (120.0, 80.0));
        assert_eq!((press.x, press.y), (120.0, 80.0));
    }

    #[test]
    fn pointer_down_on_a_wrong_typed_dataset_is_a_no_op() {
        let dataset = RefAny::new(0u16);
        let (update, _) = with_callback_info_at(cursor_at(1.0, 1.0), |info| {
            map_on_pointer_down(dataset.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
    }

    #[test]
    fn pointer_move_without_an_anchor_does_not_pan() {
        let mut dataset = RefAny::new(cache_at(37.0, -122.0, 4.0));
        let (update, _) = with_callback_info_at(cursor_at(500.0, 500.0), |info| {
            map_on_pointer_move(dataset.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert_eq!(cache.viewport.centre_lon_deg, -122.0);
        assert_eq!(cache.viewport.centre_lat_deg, 37.0);
    }

    #[test]
    fn pointer_move_pans_by_the_exact_mercator_delta_and_re_anchors() {
        let mut cache = cache_at(0.0, 0.0, 2.0);
        cache.drag_anchor = Some(LogicalPosition::new(100.0, 100.0));
        let mut dataset = RefAny::new(cache);
        let (_, changes) = with_callback_info_at(cursor_at(150.0, 100.0), |info| {
            map_on_pointer_move(dataset.clone(), info)
        });
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        // world_px = 256 * 2^2 = 1024 → d_lon = -50 * 360 / 1024.
        close(cache.viewport.centre_lon_deg, -50.0 * 360.0 / 1024.0, 1e-9);
        close(cache.viewport.centre_lat_deg, 0.0, 1e-9);
        let anchor = cache.drag_anchor.expect("anchor must follow the cursor");
        assert_eq!((anchor.x, anchor.y), (150.0, 100.0));
        drop(cache);
        assert!(
            changes
                .iter()
                .any(|c| matches!(c, CallbackChange::UpdateAllVirtualViews)),
            "a pan must request a virtual-view re-render"
        );
    }

    #[test]
    fn pointer_move_ignores_sub_half_pixel_jitter() {
        let mut cache = cache_at(10.0, 20.0, 4.0);
        cache.drag_anchor = Some(LogicalPosition::new(100.0, 100.0));
        let mut dataset = RefAny::new(cache);
        let (update, _) = with_callback_info_at(cursor_at(100.4, 99.7), |info| {
            map_on_pointer_move(dataset.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert_eq!(cache.viewport.centre_lon_deg, 20.0, "jitter must not pan");
        assert_eq!(cache.viewport.centre_lat_deg, 10.0);
    }

    #[test]
    fn pointer_move_with_a_nan_viewport_does_not_panic() {
        let mut cache = MapTileCache::new(layer_zoom(0, 19), view(f64::NAN, f64::NAN, f32::NAN));
        cache.drag_anchor = Some(LogicalPosition::new(0.0, 0.0));
        let mut dataset = RefAny::new(cache);
        let (update, _) = with_callback_info_at(cursor_at(400.0, 400.0), |info| {
            map_on_pointer_move(dataset.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(cache.viewport.centre_lon_deg.is_nan());
    }

    #[test]
    fn pointer_move_fires_the_viewport_hook_once_per_pan() {
        let mut log = RefAny::new(HookLog::default());
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.drag_anchor = Some(LogicalPosition::new(0.0, 0.0));
        cache.on_viewport_changed = OptionMapViewportChanged::Some(MapViewportChanged {
            refany: log.clone(),
            callback: (record_viewport as MapViewportChangedCallbackType).into(),
        });
        let dataset = RefAny::new(cache);
        let _ = with_callback_info_at(cursor_at(60.0, 60.0), |info| {
            map_on_pointer_move(dataset.clone(), info)
        });
        assert_eq!(hook_log(&mut log), (1, 0));
    }

    /// One pinch update over the map as the engine reports it: `scale` since
    /// the gesture began, `began` on its first update.
    fn pinch_update(scale: f32, began: bool) -> crate::managers::gesture::DetectedPinch {
        crate::managers::gesture::DetectedPinch {
            scale,
            center: LogicalPosition::new(50.0, 50.0),
            initial_distance: 100.0,
            current_distance: 100.0 * scale,
            duration_ms: 0,
            began,
            ended: false,
        }
    }

    /// Runs the map's pinch handler for one update; answers the zoom after it.
    fn zoom_after_pinch(dataset: &RefAny, pinch: crate::managers::gesture::DetectedPinch) -> f32 {
        use crate::managers::gesture::NativeGestureEvent;
        let _ = with_prepared_callback_info_at(
            cursor_at(50.0, 50.0),
            |lw| {
                lw.gesture_drag_manager
                    .inject_native_gesture(NativeGestureEvent::Pinch(pinch));
            },
            |info| map_on_pointer_move(dataset.clone(), info),
        );
        let mut dataset = dataset.clone();
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        cache.viewport.zoom
    }

    /// REPORTED (AzMaps, 2026-09-30): a trackpad pinch "works but then jitters
    /// back and forth between zooming in and out". The pinch is cumulative
    /// since its gesture began; the map zooms by the ratio of successive
    /// updates of ONE gesture and starts a new gesture from 1.0.
    #[test]
    fn a_zoom_in_pinch_only_zooms_in_and_a_second_pinch_starts_where_the_first_ended() {
        let dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let mut zoom = 4.0_f32;
        // Trackpad updates of +2 %, +1 %, +3 %: cumulative 1.02, 1.0302, 1.061106.
        for (scale, began) in [
            (1.0, true),
            (1.02, false),
            (1.0302, false),
            (1.061_106, false),
        ] {
            let now = zoom_after_pinch(&dataset, pinch_update(scale, began));
            assert!(
                now >= zoom,
                "a zoom-in update (scale {scale}) zoomed OUT: {zoom} -> {now}"
            );
            zoom = now;
        }
        assert!(
            (zoom - (4.0 + 1.061_106_f32.log2())).abs() < 1e-3,
            "the gesture zooms by its whole scale: {zoom}"
        );

        // A second gesture begins at 1.0: the map stays where the first left it.
        let at_start = zoom_after_pinch(&dataset, pinch_update(1.0, true));
        assert!(
            (at_start - zoom).abs() < 1e-5,
            "a new gesture jumped the zoom: {zoom} -> {at_start}"
        );
        let after = zoom_after_pinch(&dataset, pinch_update(1.05, false));
        assert!(after > at_start);
    }

    #[test]
    fn pointer_up_clears_every_gesture_anchor() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.drag_anchor = Some(LogicalPosition::new(5.0, 5.0));
        cache.pinch_anchor = Some(120.0);
        cache.press_origin = Some(LogicalPosition::new(5.0, 5.0));
        let mut dataset = RefAny::new(cache);
        let (update, _) = with_callback_info_at(cursor_at(5.0, 5.0), |info| {
            map_on_pointer_up(dataset.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(cache.drag_anchor.is_none());
        assert!(cache.pinch_anchor.is_none());
        assert!(cache.press_origin.is_none());
    }

    #[test]
    fn pointer_up_fires_pin_tap_for_a_tap_but_not_for_a_drag() {
        // A release within 6px of the press point is a tap.
        let mut log = RefAny::new(HookLog::default());
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.press_origin = Some(LogicalPosition::new(10.0, 10.0));
        cache.on_pin_tap = OptionMapPinTap::Some(MapPinTap {
            refany: log.clone(),
            callback: (record_pin as MapPinTapCallbackType).into(),
        });
        let dataset = RefAny::new(cache);
        let _ = with_callback_info_at(cursor_at(12.0, 12.0), |info| {
            map_on_pointer_up(dataset.clone(), info)
        });
        assert_eq!(hook_log(&mut log), (0, 1), "a 2px release is a tap");

        // A release 90px away is a drag, not a tap.
        let mut log = RefAny::new(HookLog::default());
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.press_origin = Some(LogicalPosition::new(10.0, 10.0));
        cache.on_pin_tap = OptionMapPinTap::Some(MapPinTap {
            refany: log.clone(),
            callback: (record_pin as MapPinTapCallbackType).into(),
        });
        let dataset = RefAny::new(cache);
        let _ = with_callback_info_at(cursor_at(100.0, 100.0), |info| {
            map_on_pointer_up(dataset.clone(), info)
        });
        assert_eq!(hook_log(&mut log), (0, 0), "a 90px release is a drag");
    }

    #[test]
    fn pointer_up_without_a_press_origin_never_taps() {
        let mut log = RefAny::new(HookLog::default());
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.on_pin_tap = OptionMapPinTap::Some(MapPinTap {
            refany: log.clone(),
            callback: (record_pin as MapPinTapCallbackType).into(),
        });
        let dataset = RefAny::new(cache);
        let _ = with_callback_info_at(cursor_at(10.0, 10.0), |info| {
            map_on_pointer_up(dataset.clone(), info)
        });
        assert_eq!(hook_log(&mut log), (0, 0));
    }

    #[test]
    fn pointer_up_on_a_wrong_typed_dataset_is_a_no_op() {
        // A `MapViewport` is the most plausible mix-up: same widget, wrong payload.
        let dataset = RefAny::new(MapViewport::default());
        let (update, _) = with_callback_info_at(cursor_at(1.0, 1.0), |info| {
            map_on_pointer_up(dataset.clone(), info)
        });
        assert_eq!(update, Update::DoNothing);
    }

    #[test]
    fn scroll_without_a_wheel_delta_is_a_no_op() {
        // The harness has no hit node, so `get_scroll_delta` yields 0 - the
        // handler must bail before touching the viewport.
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let (update, changes) = with_callback_info(|info| map_on_scroll(dataset.clone(), info));
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty(), "a zero-delta scroll must queue nothing");
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert_eq!(cache.viewport.zoom, 4.0);
        assert!(cache.tiles.is_empty());
    }

    #[test]
    fn scroll_on_a_wrong_typed_dataset_is_a_no_op() {
        let dataset = RefAny::new(0u8);
        let (update, _) = with_callback_info(|info| map_on_scroll(dataset.clone(), info));
        assert_eq!(update, Update::DoNothing);
    }

    // ==================================================================
    // Fetch spawning + writeback
    // ==================================================================

    #[test]
    fn spawn_pending_tile_fetches_is_a_no_op_without_a_worker() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        for x in 0..4u32 {
            cache.insert_tile(MapTileId { z: 4, x, y: 8 }, TileEntry::Pending);
        }
        let mut dataset = RefAny::new(cache);
        let (_, changes) = with_callback_info(|info| {
            let mut info = info;
            spawn_pending_tile_fetches(&mut dataset.clone(), &mut info);
        });
        assert!(changes.is_empty(), "no worker → no threads queued");
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(
            cache
                .tiles
                .values()
                .all(|e| matches!(e, TileEntry::Pending)),
            "tiles must stay Pending so the placeholder grid renders"
        );
    }

    #[test]
    fn spawn_pending_tile_fetches_caps_the_burst_at_sixteen() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.fetch_callback = Some(ThreadCallback::new(noop_worker));
        // Queue at the look the spawn pass will resolve. The harness's
        // `SystemStyle::default()` is a light theme, and the spawn dequeues
        // `Pending` jobs left over from a look the widget has moved on from —
        // this test is about the burst CAP, not about that re-keying.
        cache.cascade_scheme = Some(MapColorScheme::Light);
        for x in 0..20u32 {
            cache.insert_tile(MapTileId { z: 4, x, y: 8 }, TileEntry::Pending);
        }
        let mut dataset = RefAny::new(cache);

        // `(fetching, pending)` counts, as a plain fn so the two call sites
        // don't share one inferred closure borrow.
        fn count_states(ds: &mut RefAny) -> (usize, usize) {
            let cache = ds.downcast_ref::<MapTileCache>().expect("cache");
            let fetching = cache
                .tiles
                .values()
                .filter(|e| matches!(e, TileEntry::Fetching))
                .count();
            let pending = cache
                .tiles
                .values()
                .filter(|e| matches!(e, TileEntry::Pending))
                .count();
            (fetching, pending)
        }

        let (_, changes) = with_callback_info(|info| {
            let mut info = info;
            spawn_pending_tile_fetches(&mut dataset.clone(), &mut info);
        });
        assert_eq!(
            count_states(&mut dataset),
            (16, 4),
            "one call spawns at most 16"
        );
        assert_eq!(
            changes
                .iter()
                .filter(|c| matches!(c, CallbackChange::AddThread { .. }))
                .count(),
            16
        );

        // The second call drains the remainder - the cap bounds a burst, it
        // does not drop work.
        let _ = with_callback_info(|info| {
            let mut info = info;
            spawn_pending_tile_fetches(&mut dataset.clone(), &mut info);
        });
        assert_eq!(count_states(&mut dataset), (20, 0));
    }

    #[test]
    fn spawn_pending_tile_fetches_on_a_wrong_typed_dataset_is_a_no_op() {
        let mut dataset = RefAny::new(1234u32);
        let (_, changes) = with_callback_info(|info| {
            let mut info = info;
            spawn_pending_tile_fetches(&mut dataset, &mut info);
        });
        assert!(changes.is_empty());
    }

    /// The sweep fetches for the view the render drew, in the look the render
    /// took from the window's mode. The desktop's mode is another answer when
    /// the app pins its own: an app pinned dark on a light desktop keeps its
    /// dark tiles, and the sweep never queues the light ones.
    #[test]
    fn the_fetch_sweep_keeps_the_look_of_the_mode_the_window_shows() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.fetch_callback = Some(ThreadCallback::new(noop_worker));
        let dark = cache.layer.theme.look(MapColorScheme::Dark);
        assert_ne!(
            dark,
            cache.layer.theme.look(MapColorScheme::Light),
            "harness: the layer looks different in light and in dark"
        );
        // What the render recorded: the window shows dark.
        cache.cascade_scheme = Some(MapColorScheme::Dark);
        cache.set_active_look(dark);
        let tile = MapTileId { z: 4, x: 3, y: 8 };
        cache.insert_tile(tile, TileEntry::Pending);
        let mut dataset = RefAny::new(cache);

        // The app pins dark; the desktop (the system style) is light.
        let _ = with_prepared_callback_info_at(
            OptionLogicalPosition::None,
            |window| {
                window.mode = azul_core::window::OptionDarkLightMode::Some(DarkLightMode::Dark);
            },
            |info| {
                let mut info = info;
                spawn_pending_tile_fetches(&mut dataset.clone(), &mut info);
            },
        );

        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert_eq!(
            cache.cascade_scheme,
            Some(MapColorScheme::Dark),
            "the sweep took the desktop's light for the window's dark"
        );
        assert_eq!(cache.active_look, dark);
        assert!(
            matches!(
                cache.tiles.get(&TileStyleKey { tile, look: dark }),
                Some(TileEntry::Fetching)
            ),
            "the queued tile is fetched in the dark look the window shows"
        );
    }

    #[test]
    fn tile_writeback_marks_ready_on_an_empty_error_and_failed_otherwise() {
        let tile = MapTileId { z: 4, x: 1, y: 2 };
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));

        let ok = RefAny::new(TileReadyMsg {
            look: MapTheme::System.look(MapColorScheme::Light),
            tile,
            svg: AzString::from("<svg/>"),
            error: AzString::from(""),
            bytes: azul_css::U8Vec::from_vec(Vec::new()),
            drawn: None,
        });
        let (update, changes) =
            with_callback_info(|info| map_tile_writeback(dataset.clone(), ok.clone(), info));
        assert_eq!(update, Update::DoNothing);
        assert!(changes
            .iter()
            .any(|c| matches!(c, CallbackChange::UpdateAllVirtualViews)));
        {
            let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
            assert!(matches!(
                cache.tile_entry(tile),
                Some(TileEntry::Ready { .. })
            ));
        }

        let failed = RefAny::new(TileReadyMsg {
            look: MapTheme::System.look(MapColorScheme::Light),
            tile,
            svg: AzString::from(""),
            error: AzString::from("404"),
            bytes: azul_css::U8Vec::from_vec(Vec::new()),
            drawn: None,
        });
        let (update, _) =
            with_callback_info(|info| map_tile_writeback(dataset.clone(), failed.clone(), info));
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(matches!(
            cache.tile_entry(tile),
            Some(TileEntry::Failed { .. })
        ));
    }

    #[test]
    fn tile_writeback_accepts_a_huge_payload_and_an_out_of_range_id() {
        let tile = MapTileId {
            z: 31,
            x: u32::MAX,
            y: u32::MAX,
        };
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let msg = RefAny::new(TileReadyMsg {
            look: MapTheme::System.look(MapColorScheme::Light),
            tile,
            svg: AzString::from("<svg/>".repeat(50_000)),
            error: AzString::from(""),
            bytes: azul_css::U8Vec::from_vec(Vec::new()),
            drawn: None,
        });
        let (update, _) =
            with_callback_info(|info| map_tile_writeback(dataset.clone(), msg.clone(), info));
        assert_eq!(update, Update::DoNothing);
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(cache.tile_entry(tile).is_some());
    }

    #[test]
    fn tile_writeback_with_a_wrong_typed_message_is_a_no_op() {
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let (update, changes) =
            with_callback_info(|info| map_tile_writeback(dataset.clone(), RefAny::new(0u32), info));
        assert_eq!(update, Update::DoNothing);
        assert!(
            changes.is_empty(),
            "a bogus message must not force a re-render"
        );
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(cache.tiles.is_empty());
    }

    #[test]
    fn tile_writeback_with_a_wrong_typed_cache_is_a_no_op() {
        let msg = RefAny::new(TileReadyMsg {
            look: MapTheme::System.look(MapColorScheme::Light),
            tile: MapTileId { z: 1, x: 0, y: 0 },
            svg: AzString::from("<svg/>"),
            error: AzString::from(""),
            bytes: azul_css::U8Vec::from_vec(Vec::new()),
            drawn: None,
        });
        let (update, changes) =
            with_callback_info(|info| map_tile_writeback(RefAny::new(9u64), msg.clone(), info));
        assert_eq!(update, Update::DoNothing);
        assert!(changes.is_empty());
    }

    // ── The two axes: cartography (the app's) vs light/dark (the cascade's) ──

    #[test]
    fn a_look_is_a_theme_taken_to_a_colour_scheme_and_every_theme_has_both() {
        // The property that makes (theme, scheme) a real product rather than
        // ten ad-hoc enum variants: every cartography renders in either
        // scheme, and the look you get back says which scheme it is.
        for theme in [
            MapTheme::Positron,
            MapTheme::Bright,
            MapTheme::Liberty,
            MapTheme::Google,
            MapTheme::Apple,
        ] {
            for scheme in [MapColorScheme::Light, MapColorScheme::Dark] {
                let look = theme.look(scheme);
                assert_eq!(
                    look.is_dark(),
                    matches!(scheme, MapColorScheme::Dark),
                    "{theme:?} in {scheme:?} must render as {scheme:?}"
                );
                assert!(
                    !look.stylesheet().as_str().is_empty(),
                    "{theme:?} in {scheme:?} must have a sheet to decode with"
                );
            }
        }
    }

    #[test]
    fn no_theme_pins_a_scheme_the_cascade_always_decides() {
        // There is no "light Apple" and "dark Apple": Apple is one theme and
        // the window's scheme picks the half. `System` only adds the platform
        // family on top.
        assert_eq!(
            MapTheme::System.look(MapColorScheme::Dark),
            MapTheme::platform_family().look(MapColorScheme::Dark),
        );
        assert_eq!(
            MapTheme::Apple.look(MapColorScheme::Dark),
            MapLook::AppleDark
        );
        assert_eq!(
            MapTheme::Apple.look(MapColorScheme::Light),
            MapLook::AppleLight
        );
        assert_ne!(
            MapTheme::Google.look(MapColorScheme::Dark),
            MapTheme::Google.look(MapColorScheme::Light)
        );
        assert_eq!(MapTheme::Custom.look(MapColorScheme::Dark), MapLook::Custom);
    }

    #[test]
    fn a_colour_scheme_flip_re_keys_the_cache_and_discards_no_decoded_tile() {
        // THE REGRESSION. This used to push every decoded tile back to
        // `Pending`, so a colour scheme that settled one frame late cost a
        // second download of the entire viewport.
        let tile = MapTileId { z: 2, x: 1, y: 1 };
        let mut cache = cache_at(0.0, 0.0, 2.0);
        let light = MapTheme::Apple.look(MapColorScheme::Light);
        let dark = MapTheme::Apple.look(MapColorScheme::Dark);

        cache.mark_tile_ready(
            TileStyleKey { tile, look: light },
            AzString::from("<svg id='l'/>"),
        );
        assert!(cache.set_active_look(dark), "the look moved");

        assert!(
            matches!(
                cache.tiles.get(&TileStyleKey { tile, look: light }),
                Some(TileEntry::Ready { .. })
            ),
            "the light tile is still correct data for the light look and must survive the flip — \
             re-key, never invalidate"
        );
        assert_eq!(cache.active_look, dark);
    }

    #[test]
    fn an_unstyled_look_falls_back_to_a_decoded_one_instead_of_a_grey_placeholder() {
        let tile = MapTileId { z: 2, x: 1, y: 1 };
        let mut cache = cache_at(0.0, 0.0, 2.0);
        let light = MapTheme::Apple.look(MapColorScheme::Light);
        let dark = MapTheme::Apple.look(MapColorScheme::Dark);
        cache.mark_tile_ready(
            TileStyleKey { tile, look: light },
            AzString::from("<svg id='l'/>"),
        );

        let (got, svg) = cache
            .best_available_svg(tile, dark)
            .expect("the light tile must stand in while the dark one styles");
        assert_eq!(got, light, "real cartography beats a grey box");
        assert_eq!(svg.as_str(), "<svg id='l'/>");

        // An exact hit always wins over the stand-in.
        cache.mark_tile_ready(
            TileStyleKey { tile, look: dark },
            AzString::from("<svg id='d'/>"),
        );
        let (got, svg) = cache.best_available_svg(tile, dark).expect("exact hit");
        assert_eq!(got, dark);
        assert_eq!(svg.as_str(), "<svg id='d'/>");
    }

    #[test]
    fn the_writeback_files_a_tile_under_its_own_look_and_caches_the_payload() {
        // The old writeback compared the arriving theme against the cache's
        // single `decoded_theme` and, on a mismatch, threw the decoded tile
        // away and re-queued it — the second fetch of every tile. And it logged
        // `ok=true` on the way past, before the check that discarded it.
        let tile = MapTileId { z: 4, x: 1, y: 2 };
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let arrived_for = MapTheme::Apple.look(MapColorScheme::Dark);
        {
            let mut c = dataset.downcast_mut::<MapTileCache>().expect("cache");
            c.set_active_look(MapTheme::Apple.look(MapColorScheme::Light));
        }

        let msg = RefAny::new(TileReadyMsg {
            tile,
            svg: AzString::from("<svg/>"),
            error: AzString::from(""),
            look: arrived_for,
            bytes: azul_css::U8Vec::from_vec(Vec::from([1u8, 2, 3])),
            drawn: None,
        });
        let _ = with_callback_info(|info| map_tile_writeback(dataset.clone(), msg.clone(), info));

        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        assert!(
            matches!(
                cache.tiles.get(&TileStyleKey {
                    tile,
                    look: arrived_for
                }),
                Some(TileEntry::Ready { .. })
            ),
            "a result for a look the widget has since left is still correct data for that look: \
             it must be filed, not re-queued"
        );
        assert_eq!(
            cache.tile_bytes.get(&tile).map(|b| b.as_ref().to_vec()),
            Some(Vec::from([1u8, 2, 3])),
            "the payload must be cached so no look ever re-downloads this tile"
        );
    }

    #[test]
    fn the_byte_cache_is_keyed_by_coordinates_so_every_look_shares_one_download() {
        let tile = MapTileId { z: 2, x: 1, y: 1 };
        let mut cache = cache_at(0.0, 0.0, 2.0);
        cache
            .tile_bytes
            .insert(tile, azul_css::U8Vec::from_vec(Vec::from([9u8])));
        for scheme in [MapColorScheme::Light, MapColorScheme::Dark] {
            cache.mark_tile_ready(
                TileStyleKey {
                    tile,
                    look: MapTheme::Google.look(scheme),
                },
                AzString::from("<svg/>"),
            );
        }
        assert_eq!(cache.tiles.len(), 2, "two looks are two styled entries");
        assert_eq!(
            cache.tile_bytes.len(),
            1,
            "but the geometry behind them is downloaded exactly once"
        );
    }

    #[test]
    fn after_mount_installs_the_sweep_timer_and_asks_for_a_re_render() {
        let dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let (update, changes) =
            with_callback_info(|info| map_on_after_mount(dataset.clone(), info));
        assert_eq!(update, Update::DoNothing);
        // The fade timer may start beside it (the first render's labels
        // fade in); the sweep is the timer running `map_fetch_sweep_tick`.
        let sweep = map_fetch_sweep_tick as usize;
        assert_eq!(
            changes
                .iter()
                .filter(|c| matches!(
                    c,
                    CallbackChange::AddTimer { timer, .. } if timer.callback.cb as usize == sweep
                ))
                .count(),
            1,
            "exactly one sweep timer per mount"
        );
        assert!(changes
            .iter()
            .any(|c| matches!(c, CallbackChange::UpdateAllVirtualViews)));
    }

    #[test]
    fn after_mount_on_a_wrong_typed_dataset_still_installs_the_timer() {
        // The timer is unconditional; only the fetch spawn depends on the cache.
        let dataset = RefAny::new(0u8);
        let (update, changes) =
            with_callback_info(|info| map_on_after_mount(dataset.clone(), info));
        assert_eq!(update, Update::DoNothing);
        assert!(changes
            .iter()
            .any(|c| matches!(c, CallbackChange::AddTimer { .. })));
    }

    // ==================================================================
    // map_widget_render  (VirtualView callback)
    // ==================================================================

    #[test]
    fn render_with_non_finite_or_empty_bounds_emits_no_dom() {
        let dataset = RefAny::new(cache_at(0.0, 0.0, 3.0));
        for (w, h) in [
            (0.0_f32, 0.0_f32),
            (0.0, 600.0),
            (800.0, 0.0),
            (-800.0, -600.0),
            (f32::NAN, 600.0),
            (800.0, f32::NAN),
            (f32::INFINITY, 600.0),
            (800.0, f32::NEG_INFINITY),
        ] {
            let ret = with_virtual_view_info(w, h, |info| map_widget_render(dataset.clone(), info));
            assert!(
                rendered_child_count(&ret).is_none(),
                "bounds {w}x{h} must render nothing until layout settles"
            );
        }
    }

    /// A turned (heading-up) map draws its tiles out to the view's corners:
    /// the view clips them, and the turned canvas does not cut them to its
    /// own unturned box first, which left the corners bare (MAPS22).
    #[test]
    fn a_turned_map_is_cut_at_the_view_and_not_at_its_canvas() {
        use azul_css::props::{layout::overflow::LayoutOverflow, property::CssProperty};
        let mut cache = cache_at(48.2, 16.37, 12.0);
        cache.viewport.bearing_deg = 45.0;
        let dataset = RefAny::new(cache);
        let ret = with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        let OptionDom::Some(root) = &ret.dom else {
            panic!("a finite box renders");
        };
        let clips = |node: &Dom| {
            node.css
                .as_ref()
                .iter()
                .flat_map(|sheet| sheet.iter_inline_properties())
                .any(|(p, _)| match p {
                    CssProperty::OverflowX(v) | CssProperty::OverflowY(v) => {
                        v.get_property().is_some_and(|o| *o == LayoutOverflow::Hidden)
                    }
                    _ => false,
                })
        };
        assert!(clips(root), "harness: the view clips what lies outside it");
        let grid = root.children.as_ref().first().expect("the tile canvas");
        assert!(
            !clips(grid),
            "the turned canvas cut its tiles to its own unturned box: bare corners"
        );
    }

    #[test]
    fn render_with_a_wrong_typed_dataset_emits_no_dom() {
        let dataset = RefAny::new(0u32);
        let ret = with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        assert!(rendered_child_count(&ret).is_none());
    }

    #[test]
    fn render_marks_every_visible_tile_pending_and_emits_one_div_each() {
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 2.0));
        let expected = map_visible_tiles(
            &view(0.0, 0.0, 2.0),
            LogicalSize::new(800.0, 600.0),
            &layer_zoom(0, 19),
        );
        let ret = with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        assert_eq!(
            rendered_child_count(&ret),
            Some(expected.len()),
            "one div per visible tile"
        );
        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        for tile in &expected {
            assert!(
                matches!(cache.tile_entry(*tile), Some(TileEntry::Pending)),
                "tile {tile:?} must be queued by the render pass"
            );
        }
    }

    #[test]
    fn render_reports_the_bounds_back_as_the_scroll_size() {
        let dataset = RefAny::new(cache_at(0.0, 0.0, 2.0));
        let ret = with_virtual_view_info(640.0, 480.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        assert_eq!(ret.materialized.size.width, 640.0);
        assert_eq!(ret.materialized.size.height, 480.0);
        assert_eq!(ret.virtual_rect.size.width, 640.0);
        assert_eq!(ret.virtual_rect.size.height, 480.0);
        assert_eq!(
            (ret.materialized.origin.x, ret.materialized.origin.y),
            (0.0, 0.0)
        );
        assert_eq!(
            (ret.virtual_rect.origin.x, ret.virtual_rect.origin.y),
            (0.0, 0.0)
        );
    }

    #[test]
    fn render_falls_back_to_a_glyph_when_a_ready_tile_holds_garbage() {
        // A worker can hand back anything; an unparseable payload must degrade
        // to the placeholder text child, not panic the render pass.
        let mut cache = cache_at(0.0, 0.0, 2.0);
        for tile in map_visible_tiles(
            &view(0.0, 0.0, 2.0),
            LogicalSize::new(512.0, 512.0),
            &layer_zoom(0, 19),
        ) {
            cache.insert_tile(
                tile,
                TileEntry::Ready {
                    svg: AzString::from("not xml at all <<<"),
                },
            );
        }
        let dataset = RefAny::new(cache);
        let ret = with_virtual_view_info(512.0, 512.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        assert!(
            rendered_child_count(&ret).is_some_and(|n| n > 0),
            "garbage tiles still render their placeholder"
        );
    }

    #[test]
    fn render_handles_mixed_tile_states_including_failures() {
        let mut cache = cache_at(0.0, 0.0, 2.0);
        let tiles = map_visible_tiles(
            &view(0.0, 0.0, 2.0),
            LogicalSize::new(512.0, 512.0),
            &layer_zoom(0, 19),
        );
        for (i, tile) in tiles.iter().enumerate() {
            match i % 4 {
                0 => cache.insert_tile(*tile, TileEntry::Pending),
                1 => cache.insert_tile(*tile, TileEntry::Fetching),
                2 => cache.insert_tile(
                    *tile,
                    TileEntry::Failed {
                        error: AzString::from("\u{1F600} failed"),
                    },
                ),
                _ => cache.insert_tile(
                    *tile,
                    TileEntry::Ready {
                        svg: AzString::from(""),
                    },
                ),
            }
        }
        let dataset = RefAny::new(cache);
        let ret = with_virtual_view_info(512.0, 512.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        assert_eq!(rendered_child_count(&ret), Some(tiles.len()));
    }

    #[test]
    fn render_clamps_an_out_of_band_zoom_and_stays_bounded() {
        // A single-zoom layer with a viewport far outside it: the grid must
        // collapse onto the one supported zoom, not enumerate a huge range.
        //
        // NOTE: `min_zoom > max_zoom` is deliberately NOT exercised here - the
        // `i32::clamp(min, max)` in `map_widget_render` panics on an inverted
        // band (see the report accompanying these tests).
        for zoom in [0.0_f32, 1.0, 3.0, 25.0, f32::INFINITY] {
            let cache = MapTileCache::new(layer_zoom(3, 3), view(0.0, 0.0, zoom));
            let dataset = RefAny::new(cache);
            let ret = with_virtual_view_info(800.0, 600.0, |info| {
                map_widget_render(dataset.clone(), info)
            });
            let n = rendered_child_count(&ret).expect("a finite box must render");
            assert!(n > 0 && n < 4096, "zoom {zoom} produced {n} tiles");
        }
    }

    #[test]
    fn render_is_stable_across_repeated_invocations() {
        let dataset = RefAny::new(cache_at(48.1372, 11.5756, 5.0));
        let first = with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        let second = with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        assert_eq!(rendered_child_count(&first), rendered_child_count(&second));
    }

    #[test]
    fn wanted_tiles_contains_exactly_what_it_lists_across_the_antimeridian() {
        // z3 has 8 columns; x -2..=1 wraps to columns 6, 7, 0, 1.
        let wanted = WantedTiles {
            z: 3,
            x_min: -2,
            x_max: 1,
            y_min: 2,
            y_max: 4,
        };
        let listed: alloc::collections::BTreeSet<MapTileId> = wanted.tiles().collect();
        assert_eq!(listed.len(), 12);
        for x in 0..8 {
            for y in 0..8 {
                let tile = MapTileId { z: 3, x, y };
                assert_eq!(wanted.contains(tile), listed.contains(&tile), "{tile:?}");
            }
        }
        assert!(
            !wanted.contains(MapTileId { z: 4, x: 0, y: 2 }),
            "another zoom"
        );
    }

    #[test]
    fn a_range_wider_than_the_world_wants_every_column() {
        let wanted = WantedTiles {
            z: 1,
            x_min: -3,
            x_max: 3,
            y_min: 0,
            y_max: 1,
        };
        assert!(wanted.contains(MapTileId { z: 1, x: 0, y: 0 }));
        assert!(wanted.contains(MapTileId { z: 1, x: 1, y: 1 }));
    }

    #[test]
    fn a_spawn_pass_forgets_queued_tiles_the_view_moved_away_from() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        let look = cache.current_look();
        let before = WantedTiles {
            z: 4,
            x_min: 0,
            x_max: 3,
            y_min: 0,
            y_max: 3,
        };
        cache.want_tiles(before, look);
        // One of the old tiles is already downloading, one is done.
        let running = MapTileId { z: 4, x: 0, y: 0 };
        let done = MapTileId { z: 4, x: 1, y: 0 };
        cache.insert_tile(running, TileEntry::Fetching);
        cache.insert_tile(
            done,
            TileEntry::Ready {
                svg: AzString::from("<svg/>"),
            },
        );

        // The view moves to a range that shares no tile with the old one.
        let after = WantedTiles {
            z: 4,
            x_min: 8,
            x_max: 9,
            y_min: 8,
            y_max: 9,
        };
        cache.want_tiles(after, look);
        cache.drop_unwanted_pending();

        for (key, entry) in &cache.tiles {
            if matches!(entry, TileEntry::Pending) {
                assert!(
                    after.contains(key.tile),
                    "{:?} should have been forgotten",
                    key.tile
                );
            }
        }
        assert_eq!(cache.pending_tiles_nearest_first().len(), 4);
        assert!(
            matches!(cache.tile_entry(running), Some(TileEntry::Fetching)),
            "a running download is left alone"
        );
        assert!(matches!(
            cache.tile_entry(done),
            Some(TileEntry::Ready { .. })
        ));
    }

    #[test]
    fn nothing_is_forgotten_before_the_first_render_says_what_it_wants() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.insert_tile(MapTileId { z: 4, x: 3, y: 3 }, TileEntry::Pending);
        cache.drop_unwanted_pending();
        assert_eq!(cache.pending_tiles_nearest_first().len(), 1);
    }

    // ==================================================================
    // Drawn tiles: drawn ONCE on the worker, placed by every render
    // ==================================================================

    fn a_tiny_image() -> ImageRef {
        ImageRef::null_image(1, 1, azul_core::resources::RawImageFormat::RGBA8, Vec::new())
    }

    fn drawing(image: &ImageRef, labels: Vec<TileLabel>) -> DrawnTile {
        DrawnTile {
            image: Some(image.clone()),
            geometry_svg: AzString::from(""),
            labels: Arc::new(labels),
        }
    }

    fn a_label(text: &str, x: f32, y: f32, priority: i32) -> TileLabel {
        TileLabel {
            x,
            y,
            text: text.to_string(),
            size: 12.0,
            fill: "#333333".to_string(),
            halo: "#ffffff".to_string(),
            priority,
            kind: "place".to_string(),
            italic: false,
            angle: 0.0,
        }
    }

    fn the_grid(ret: &VirtualViewReturn) -> &Dom {
        match &ret.dom {
            OptionDom::Some(view) => view
                .children
                .as_slice()
                .first()
                .expect("the view holds the tile grid"),
            OptionDom::None => panic!("a finite box must render the tile grid"),
        }
    }

    /// Every image node of a rendered tree, by identity.
    fn image_ids(dom: &Dom) -> Vec<azul_core::resources::ImageRefHash> {
        fn walk(d: &Dom, out: &mut Vec<azul_core::resources::ImageRefHash>) {
            if let azul_core::dom::NodeType::Image(image) = d.root.get_node_type() {
                out.push(image.get_hash());
            }
            for child in d.children.as_slice() {
                walk(child, out);
            }
        }
        let mut out = Vec::new();
        walk(dom, &mut out);
        out
    }

    /// A 512 x 512 view at zoom 2 whose visible tiles are all drawn with
    /// `image` and `labels`; the tiles it shows.
    fn drawn_view(image: &ImageRef, labels: &[TileLabel]) -> (RefAny, Vec<MapTileId>) {
        let mut cache = cache_at(0.0, 0.0, 2.0);
        let look = cache.current_look();
        let tiles = map_visible_tiles(
            &view(0.0, 0.0, 2.0),
            LogicalSize::new(512.0, 512.0),
            &layer_zoom(0, 19),
        );
        for tile in &tiles {
            cache.mark_tile_drawn(
                TileStyleKey { tile: *tile, look },
                drawing(image, labels.to_vec()),
            );
        }
        (RefAny::new(cache), tiles)
    }

    #[test]
    fn a_drawn_tile_is_placed_as_the_workers_image_on_every_render_and_never_rasterised_again() {
        // The render used to parse and rasterise every visible tile's SVG on
        // EVERY render, on the UI thread - each pan frame drew ~20 tiles at
        // 512 x 512, and each fresh image was a new texture to upload.
        let image = a_tiny_image();
        let (dataset, tiles) = drawn_view(&image, &[]);
        for pass in 0..2 {
            let ret = with_virtual_view_info(512.0, 512.0, |info| {
                map_widget_render(dataset.clone(), info)
            });
            let ids = image_ids(the_grid(&ret));
            assert_eq!(
                ids.len(),
                tiles.len(),
                "pass {pass}: one image per drawn tile: {ids:?}"
            );
            assert!(
                ids.iter().all(|id| *id == image.get_hash()),
                "pass {pass}: the render must place the image the worker drew, not draw a new one"
            );
        }
    }

    #[test]
    fn a_drawn_tiles_labels_reach_the_grid_from_its_drawing_without_any_svg() {
        let image = a_tiny_image();
        let (dataset, tiles) = drawn_view(&image, &[a_label("Atlantis", 128.0, 128.0, 100)]);
        let ret = with_virtual_view_info(512.0, 512.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        let children = the_grid(&ret).children.as_slice().len();
        assert!(
            children > tiles.len(),
            "the drawing's labels must be laid out over the tiles ({children} nodes for {} tiles)",
            tiles.len()
        );
        assert!(
            children <= 2 * tiles.len(),
            "one label per tile at most ({children} nodes for {} tiles)",
            tiles.len()
        );
    }

    #[test]
    fn an_unchanged_view_rendered_twice_draws_the_same_labels_under_the_same_keys() {
        let image = a_tiny_image();
        let (dataset, tiles) = drawn_view(
            &image,
            &[
                a_label("Atlantis", 128.0, 128.0, 100),
                a_label("Lemuria", 140.0, 130.0, 100),
            ],
        );
        let label_keys = |ret: &VirtualViewReturn| -> Vec<Option<u64>> {
            the_grid(ret)
                .children
                .as_slice()
                .iter()
                .skip(tiles.len())
                .map(|label| label.root.get_key())
                .collect()
        };
        let first = label_keys(&with_virtual_view_info(512.0, 512.0, |info| {
            map_widget_render(dataset.clone(), info)
        }));
        let second = label_keys(&with_virtual_view_info(512.0, 512.0, |info| {
            map_widget_render(dataset.clone(), info)
        }));
        assert!(!first.is_empty(), "the drawings' labels are drawn");
        assert_eq!(first, second, "the same labels, in the same order, under the same keys");
    }

    #[test]
    fn every_tile_node_is_keyed_by_its_tile_and_keeps_the_key_across_renders() {
        let dataset = RefAny::new(cache_at(48.1372, 11.5756, 5.0));
        let keys = |ret: &VirtualViewReturn| -> Vec<Option<u64>> {
            the_grid(ret)
                .children
                .as_slice()
                .iter()
                .map(|tile| tile.root.get_key())
                .collect()
        };
        let first = keys(&with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        }));
        let second = keys(&with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        }));
        assert!(
            !first.is_empty() && first.iter().all(Option::is_some),
            "every tile node carries a key: {first:?}"
        );
        assert_eq!(first, second, "the same tiles keep the same keys");
        let distinct: alloc::collections::BTreeSet<u64> = first.iter().flatten().copied().collect();
        assert_eq!(distinct.len(), first.len(), "no two tiles share a key");
    }

    #[test]
    fn a_tile_keeps_its_key_when_the_view_pans_so_the_diff_pairs_it_by_key() {
        let mut dataset = RefAny::new(cache_at(48.1372, 11.5756, 5.0));
        let keys = |dataset: &RefAny| -> alloc::collections::BTreeSet<u64> {
            let ret = with_virtual_view_info(800.0, 600.0, |info| {
                map_widget_render(dataset.clone(), info)
            });
            the_grid(&ret)
                .children
                .as_slice()
                .iter()
                .filter_map(|tile| tile.root.get_key())
                .collect()
        };
        let before = keys(&dataset);
        dataset
            .downcast_mut::<MapTileCache>()
            .expect("cache")
            .viewport
            .centre_lon_deg += 2.0;
        let after = keys(&dataset);
        assert!(!before.is_empty(), "the tile nodes are keyed");
        assert!(
            before.intersection(&after).count() * 2 >= before.len(),
            "a pan of a fraction of the view keeps most tiles - and their keys: {} of {}",
            before.intersection(&after).count(),
            before.len()
        );
    }

    #[cfg(all(feature = "xml", feature = "cpurender"))]
    #[test]
    fn drawing_a_tile_rasterises_its_geometry_and_keeps_only_its_most_important_labels() {
        use core::fmt::Write;
        let mut svg = String::from(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 256 256\" width=\"256\" \
             height=\"256\"><rect x=\"0\" y=\"0\" width=\"256\" height=\"256\" fill=\"#ffeedd\" />",
        );
        svg.push_str(TILE_LABELS_OPEN);
        for i in 0..60 {
            let _ = write!(
                svg,
                "<text x=\"{}\" y=\"10\" data-priority=\"{}\">L{i}</text>",
                i * 4,
                1000 - i
            );
        }
        svg.push_str("</g></svg>");

        let drawn = draw_tile_svg(&svg);
        assert!(drawn.image.is_some(), "the geometry is rasterised (on the worker)");
        assert!(
            drawn.geometry_svg.as_str().is_empty(),
            "a rasterised tile keeps no SVG"
        );
        assert_eq!(
            drawn.labels.len(),
            MAX_LABELS_PER_TILE,
            "a tile hands the render at most MAX_LABELS_PER_TILE labels"
        );
        assert_eq!(drawn.labels[0].text, "L59", "the most important first");
        assert!(drawn.labels.windows(2).all(|w| w[0].priority <= w[1].priority));

        let garbage = draw_tile_svg("not xml at all <<<");
        assert!(garbage.image.is_none(), "an unreadable tile has no image");
        assert!(
            garbage.geometry_svg.as_str().is_empty(),
            "and nothing a render would try to draw again on every frame"
        );
        assert!(garbage.labels.is_empty());
    }

    #[test]
    fn the_writeback_files_the_workers_drawing_under_its_tile_and_look() {
        let tile = MapTileId { z: 4, x: 1, y: 2 };
        let look = MapTheme::System.look(MapColorScheme::Light);
        let image = a_tiny_image();
        let mut dataset = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let msg = RefAny::new(TileReadyMsg {
            tile,
            svg: AzString::from(""),
            error: AzString::from(""),
            look,
            bytes: azul_css::U8Vec::from_vec(Vec::from([7u8])),
            drawn: Some(drawing(&image, Vec::new())),
        });
        let _ = with_callback_info(|info| map_tile_writeback(dataset.clone(), msg.clone(), info));

        let cache = dataset.downcast_ref::<MapTileCache>().expect("cache");
        let key = TileStyleKey { tile, look };
        assert!(matches!(cache.tiles.get(&key), Some(TileEntry::Ready { .. })));
        let filed = cache
            .drawn
            .get(&key)
            .expect("the worker's drawing is filed under the tile's key");
        assert_eq!(
            filed.image.as_ref().map(ImageRef::get_hash),
            Some(image.get_hash())
        );
        assert_eq!(
            cache.tile_bytes.get(&tile).map(|b| b.as_ref().to_vec()),
            Some(Vec::from([7u8])),
            "the payload is kept: an evicted drawing is redrawn without a download"
        );
    }

    #[test]
    fn the_drawings_are_bounded_and_the_ones_in_view_stay() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        let look = cache.current_look();
        let image = a_tiny_image();
        // The view wants the 4 x 4 tiles around the centre tile (8, 8).
        let wanted = WantedTiles {
            z: 4,
            x_min: 6,
            x_max: 9,
            y_min: 6,
            y_max: 9,
        };
        cache.want_tiles(wanted, look);
        for x in 0..16u32 {
            for y in 0..16u32 {
                cache.mark_tile_drawn(
                    TileStyleKey {
                        tile: MapTileId { z: 4, x, y },
                        look,
                    },
                    drawing(&image, Vec::new()),
                );
            }
        }
        assert_eq!(cache.drawn.len(), 256);
        cache.prune_distant_tiles();
        assert!(
            cache.drawn.len() <= MAX_DRAWN_TILES,
            "{} drawings (1 MB each) kept",
            cache.drawn.len()
        );
        for tile in wanted.tiles() {
            assert!(
                cache.drawn.contains_key(&TileStyleKey { tile, look }),
                "{tile:?} is in view: its drawing stays"
            );
        }
        let far = TileStyleKey {
            tile: MapTileId { z: 4, x: 0, y: 15 },
            look,
        };
        assert!(!cache.drawn.contains_key(&far), "the farthest drawing goes");
        assert!(
            !cache.tiles.contains_key(&far),
            "and its entry with it: should the view want the tile again, it is queued and \
             redrawn from its bytes"
        );
    }

    #[test]
    fn the_map_view_carries_a_marker_its_cache_knows_and_a_rebuild_adopts_the_new_one() {
        let marker_of = |dom: &Dom| dom.children.as_slice()[0].root.get_marker().cloned();
        let mut first = MapWidget::create(MapTileLayer::default()).dom();
        let m1 = marker_of(&first).expect("the map's VirtualView node carries a marker");
        let mut old = first.root.get_dataset_mut().expect("dataset").clone();
        assert_eq!(
            old.downcast_ref::<MapTileCache>().expect("cache").view_marker,
            m1,
            "the cache knows its view's marker"
        );
        let mut second = MapWidget::create(MapTileLayer::default()).dom();
        let m2 = marker_of(&second).expect("every build marks its view");
        assert_ne!(m1, m2, "two builds, two markers");
        let rebuilt = second.root.get_dataset_mut().expect("dataset").clone();
        let mut kept = merge_map_tile_cache(rebuilt, old);
        assert_eq!(
            kept.downcast_ref::<MapTileCache>().expect("cache").view_marker,
            m2,
            "the kept cache re-renders the view that is in the tree now"
        );
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::cast_possible_truncation)]
mod overlay_tests {
    use azul_core::{
        a11y::AccessibilityRole,
        dom::SvgNodeData,
        geom::{LogicalPosition, LogicalSize},
    };

    use azul_core::svg::SvgPathElement;
    use azul_css::props::basic::color::ColorU;

    use super::{autotest_generated::*, overlay::MapCamera, *};
    use crate::callbacks::CallbackChange;

    fn place(lat: f64, lon: f64) -> MapLatLon {
        MapLatLon {
            lat_deg: lat,
            lon_deg: lon,
        }
    }

    fn line(points: &[(f64, f64)]) -> MapLatLonVec {
        MapLatLonVec::from_vec(points.iter().map(|&(lat, lon)| place(lat, lon)).collect())
    }

    fn turned(lat: f64, lon: f64, zoom: f32, bearing: f32, pitch: f32) -> MapViewport {
        MapViewport {
            bearing_deg: bearing,
            pitch_deg: pitch,
            ..view(lat, lon, zoom)
        }
    }

    fn near(a: (f64, f64), b: (f64, f64), eps: f64) -> bool {
        (a.0 - b.0).abs() <= eps && (a.1 - b.1).abs() <= eps
    }

    /// The first node of `dom` (itself included) that `pred` accepts.
    fn find<'a>(dom: &'a Dom, pred: &dyn Fn(&Dom) -> bool) -> Option<&'a Dom> {
        if pred(dom) {
            return Some(dom);
        }
        dom.children.as_slice().iter().find_map(|c| find(c, pred))
    }

    fn named(name: &'static str) -> impl Fn(&Dom) -> bool {
        move |d: &Dom| {
            d.root
                .get_accessibility_info()
                .and_then(|a| a.accessibility_name.as_ref())
                .is_some_and(|n| n.as_str() == name)
        }
    }

    fn is_grid(d: &Dom) -> bool {
        d.root
            .get_accessibility_info()
            .is_some_and(|a| a.role == AccessibilityRole::Graphic)
    }

    fn has_path(d: &Dom) -> bool {
        matches!(d.root.get_svg_data(), Some(SvgNodeData::Path(_)))
    }

    #[derive(Default)]
    struct Taps {
        markers: Vec<u64>,
        pins: Vec<MapLatLon>,
    }

    extern "C" fn record_marker(mut data: RefAny, _: CallbackInfo, id: u64) -> Update {
        if let Some(mut taps) = data.downcast_mut::<Taps>() {
            taps.markers.push(id);
        }
        Update::RefreshDom
    }

    extern "C" fn record_pin_tap(mut data: RefAny, _: CallbackInfo, coord: MapLatLon) -> Update {
        if let Some(mut taps) = data.downcast_mut::<Taps>() {
            taps.pins.push(coord);
        }
        Update::RefreshDom
    }

    #[test]
    fn a_camera_that_turns_the_map_clockwise_shows_north_on_the_right() {
        let camera = MapCamera::of(&turned(0.0, 0.0, 4.0, 90.0, 0.0), 800.0, 600.0)
            .expect("a turned map has a camera");
        let north_of_centre = camera.project((400.0, 200.0)).expect("in view");
        assert!(
            near(north_of_centre, (500.0, 300.0), 0.05),
            "100 px north of the centre shows 100 px right of it: {north_of_centre:?}"
        );
        assert!(
            MapCamera::of(&view(0.0, 0.0, 4.0), 800.0, 600.0).is_none(),
            "the flat map needs no camera"
        );
    }

    #[test]
    fn a_point_unprojected_from_the_screen_is_the_grid_point_drawn_there() {
        let camera = MapCamera::of(&turned(0.0, 0.0, 4.0, 30.0, 45.0), 800.0, 600.0)
            .expect("a tilted map has a camera");
        for p in [(400.0, 300.0), (120.0, 80.0), (700.0, 550.0), (40.0, 590.0)] {
            let screen = camera.project(p).expect("in front of the eye");
            let back = camera.unproject(screen).expect("below the horizon");
            assert!(near(back, p, 1e-3), "{p:?} -> {screen:?} -> {back:?}");
        }
        let far = camera.project((400.0, 0.0)).expect("in view");
        let close = camera.project((400.0, 600.0)).expect("in view");
        assert!(
            (300.0 - far.1).abs() < (close.1 - 300.0).abs(),
            "the tilt leans the top away: it shows smaller ({far:?} vs {close:?})"
        );
    }

    #[test]
    fn a_tap_on_a_turned_map_lands_on_the_place_under_the_finger() {
        let viewport = turned(48.0, 11.0, 12.0, 90.0, 0.0);
        let container = LogicalSize::new(800.0, 600.0);
        let right_of_centre =
            MapWidget::latlon_at_px(viewport, LogicalPosition::new(500.0, 300.0), container);
        assert!(
            (right_of_centre.lon_deg - 11.0).abs() < 1e-6,
            "the screen's right is the ground's north: same longitude, {right_of_centre:?}"
        );
        assert!(
            right_of_centre.lat_deg > 48.0 + 1e-3,
            "...and further north: {right_of_centre:?}"
        );
        let back = MapWidget::px_at_latlon(viewport, right_of_centre, container);
        assert!(
            near((f64::from(back.x), f64::from(back.y)), (500.0, 300.0), 0.05),
            "and the place is drawn where it was tapped: {back:?}"
        );
    }

    #[test]
    fn a_place_far_from_the_centre_is_projected_onto_the_tile_grid() {
        // Frankfurt in the middle, Berlin 2.4 degrees further north at zoom 6:
        // the tiles put Berlin where the Mercator projection does, so must a pin.
        let viewport = view(50.1109, 8.6821, 6.0);
        let container = LogicalSize::new(800.0, 600.0);
        let berlin = place(52.52, 13.405);
        let n = 64.0;
        let expected = (
            400.0 + (lon_to_tile_x(berlin.lon_deg, n) - lon_to_tile_x(8.6821, n)) * 256.0,
            300.0 + (lat_to_tile_y(berlin.lat_deg, n) - lat_to_tile_y(50.1109, n)) * 256.0,
        );
        let p = MapWidget::px_at_latlon(viewport, berlin, container);
        assert!(
            near((f64::from(p.x), f64::from(p.y)), expected, 0.5),
            "Berlin is drawn at {p:?}, the tiles show it at {expected:?}"
        );
    }

    #[test]
    fn a_polyline_is_cut_into_the_tiles_it_crosses() {
        // A line across four tiles of zoom 4, west to east at the equator.
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.set_overlays(MapOverlayVec::from_vec(vec![MapOverlay::Polyline(
            MapPolyline::create(line(&[(1.0, -40.0), (1.0, 40.0)])),
        )]));
        let overlays = cache.overlays.clone();
        let shapes = &mut cache.overlay_cache;
        // Zoom 4 has 16 columns of 22.5 degrees: 40 W is in column 6, 40 E in
        // column 9. One degree north of the equator is in row 7.
        for x in [6_u32, 7, 8, 9] {
            let shape = shapes.tile_shape(overlays.as_slice(), 0, 4, x, 7);
            let stroke = shape.stroke.expect("the line crosses this tile");
            assert!(shape.fill.is_none(), "a line has no inside");
            for ring in stroke.rings.as_slice() {
                for item in ring.items.as_slice() {
                    let SvgPathElement::Line(l) = item else {
                        panic!("a line is straight segments");
                    };
                    for p in [l.start, l.end] {
                        assert!(
                            (-8.0..=264.0).contains(&p.x) && (-8.0..=264.0).contains(&p.y),
                            "a part is cut to its tile (and the stroke's margin): {p:?}"
                        );
                    }
                }
            }
        }
        assert!(
            shapes.tile_shape(overlays.as_slice(), 0, 4, 2, 7).stroke.is_none(),
            "a tile west of the line shows nothing of it"
        );
        assert!(
            shapes.tile_shape(overlays.as_slice(), 0, 4, 7, 3).stroke.is_none(),
            "a tile north of the line shows nothing of it"
        );
    }

    #[test]
    fn a_tiles_part_of_a_line_is_the_same_wherever_the_map_looks() {
        let overlays = MapOverlayVec::from_vec(vec![MapOverlay::Polyline(MapPolyline::create(
            line(&[(52.52, 13.40), (52.50, 13.45), (52.48, 13.38)]),
        ))]);
        // The tile of the line's first point.
        let tile = (12_u8, lon_to_tile_x(13.40, 4096.0) as u32, lat_to_tile_y(52.52, 4096.0) as u32);
        let part_seen_from = |lat: f64, lon: f64| {
            let mut cache = cache_at(lat, lon, 12.3);
            cache.set_overlays(overlays.clone());
            let all = cache.overlays.clone();
            cache
                .overlay_cache
                .tile_shape(all.as_slice(), 0, tile.0, tile.1, tile.2)
                .stroke
                .expect("the line crosses the tile")
        };
        assert_eq!(
            part_seen_from(52.50, 13.42),
            part_seen_from(52.55, 13.30),
            "a pan moves the tile's box, not the part inside it"
        );
    }

    #[test]
    fn a_polygon_is_filled_on_every_tile_it_covers() {
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.set_overlays(MapOverlayVec::from_vec(vec![MapOverlay::Polygon(
            MapPolygon::create(line(&[(30.0, -50.0), (30.0, 50.0), (-30.0, 50.0), (-30.0, -50.0)])),
        )]));
        let overlays = cache.overlays.clone();
        let inside = cache.overlay_cache.tile_shape(overlays.as_slice(), 0, 4, 8, 7);
        let fill = inside.fill.expect("a tile inside the area is filled");
        assert_eq!(fill.rings.as_slice().len(), 1, "one ring: the tile's square");
        assert!(
            inside.stroke.is_none(),
            "the outline does not pass through a tile in the middle"
        );
        let edge = cache.overlay_cache.tile_shape(overlays.as_slice(), 0, 4, 5, 7);
        assert!(edge.fill.is_some() && edge.stroke.is_some(), "the west edge's tile");
        let outside = cache.overlay_cache.tile_shape(overlays.as_slice(), 0, 4, 1, 7);
        assert_eq!(outside, overlay::TileShape::default(), "a tile outside");
    }

    #[test]
    fn the_map_view_draws_lines_on_the_ground_and_markers_upright_over_it() {
        let mut cache = cache_at(52.5163, 13.3777, 14.0);
        cache.viewport.bearing_deg = 25.0;
        cache.viewport.pitch_deg = 30.0;
        cache.set_overlays(MapOverlayVec::from_vec(vec![
            MapOverlay::Polyline(MapPolyline::create(line(&[
                (52.5163, 13.3700),
                (52.5163, 13.3850),
            ]))),
            MapOverlay::Marker(
                MapMarker::create_dot(7, place(52.5163, 13.3777), ColorU::RED)
                    .with_name(AzString::from_const_str("Brandenburg Gate")),
            ),
        ]));
        let dataset = RefAny::new(cache);
        let ret = with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        let OptionDom::Some(root) = &ret.dom else {
            panic!("a finite box renders");
        };
        let grid = find(root, &is_grid).expect("the tile grid");
        assert!(
            find(grid, &has_path).is_some(),
            "the line is drawn inside the tile grid, which carries the camera"
        );
        assert!(
            find(root, &named("Brandenburg Gate")).is_some(),
            "the marker is drawn"
        );
        assert!(
            find(grid, &named("Brandenburg Gate")).is_none(),
            "...outside the grid: the camera's tilt does not lay it flat"
        );
    }

    #[test]
    fn a_tap_on_a_marker_reports_the_marker_and_drops_no_pin() {
        let mut taps = RefAny::new(Taps::default());
        let mut cache = cache_at(0.0, 0.0, 4.0);
        cache.on_marker_tap = OptionMapMarkerTap::Some(MapMarkerTap {
            refany: taps.clone(),
            callback: (record_marker as MapMarkerTapCallbackType).into(),
        });
        cache.on_pin_tap = OptionMapPinTap::Some(MapPinTap {
            refany: taps.clone(),
            callback: (record_pin_tap as MapPinTapCallbackType).into(),
        });
        let dataset = RefAny::new(cache);
        let marker = RefAny::new(MarkerHandle {
            cache: dataset.clone(),
            id: 7,
        });
        // The press reaches the marker first and the map's view after it
        // (unless the marker stops it); so does the release.
        let (_, pressed) = with_callback_info_at(cursor_at(100.0, 100.0), |info| {
            map_marker_on_press(marker.clone(), info)
        });
        let _ = with_callback_info_at(cursor_at(100.0, 100.0), |info| {
            map_on_pointer_down(dataset.clone(), info)
        });
        let (released, _) = with_callback_info_at(cursor_at(101.0, 100.0), |info| {
            map_marker_on_release(marker.clone(), info)
        });
        let _ = with_callback_info_at(cursor_at(101.0, 100.0), |info| {
            map_on_pointer_up(dataset.clone(), info)
        });
        assert!(
            pressed.iter().any(|c| matches!(c, CallbackChange::StopPropagation)),
            "a press on a marker does not start a drag of the map"
        );
        assert_eq!(released, Update::RefreshDom, "the hook's answer is the release's");
        let taps = taps.downcast_ref::<Taps>().expect("taps");
        assert_eq!(taps.markers, vec![7], "the marker's tap");
        assert!(taps.pins.is_empty(), "a tap on a marker drops no pin");
    }

    #[test]
    fn a_drag_to_the_right_on_a_map_turned_clockwise_moves_it_south() {
        // Turned 90 degrees clockwise, the ground's north points to the
        // screen's right: dragging the ground right drags it north, so the
        // map's centre moves to a place further south.
        let mut dataset = RefAny::new(MapTileCache::new(
            layer_zoom(0, 19),
            turned(48.0, 11.0, 12.0, 90.0, 0.0),
        ));
        let _ = with_callback_info_at(cursor_at(300.0, 200.0), |info| {
            map_on_pointer_down(dataset.clone(), info)
        });
        let _ = with_callback_info_at(cursor_at(400.0, 200.0), |info| {
            map_on_pointer_move(dataset.clone(), info)
        });
        let after = dataset.downcast_ref::<MapTileCache>().expect("cache").viewport;
        assert!(
            (after.centre_lon_deg - 11.0).abs() < 1e-6,
            "an east-west line on the screen is north-south on the ground: {after:?}"
        );
        let world = 256.0 * 4096.0;
        let moved_px = (lat_to_tile_y(after.centre_lat_deg, 1.0) - lat_to_tile_y(48.0, 1.0)) * world;
        assert!(
            (moved_px - 100.0).abs() < 0.5,
            "the centre moved 100 px south on the ground: {moved_px}"
        );
    }

    #[test]
    fn the_merge_adopts_the_newest_builds_overlays_and_marker_hook() {
        let taps = RefAny::new(Taps::default());
        let old = RefAny::new(cache_at(0.0, 0.0, 4.0));
        let mut fresh = cache_at(0.0, 0.0, 4.0);
        fresh.set_overlays(MapOverlayVec::from_vec(vec![MapOverlay::Polyline(
            MapPolyline::create(line(&[(1.0, 1.0), (2.0, 2.0)])),
        )]));
        fresh.on_marker_tap = OptionMapMarkerTap::Some(MapMarkerTap {
            refany: taps,
            callback: (record_marker as MapMarkerTapCallbackType).into(),
        });
        let mut kept = merge_map_tile_cache(RefAny::new(fresh), old);
        let kept = kept.downcast_ref::<MapTileCache>().expect("cache");
        assert_eq!(kept.overlays.as_slice().len(), 1, "the newest build's line");
        assert!(kept.on_marker_tap.is_some(), "the newest build's hook");
    }

    #[test]
    fn a_line_in_a_system_colour_is_stroked_with_it_and_not_left_out() {
        use azul_css::props::{basic::color::SystemColorRef, property::CssProperty};
        // A system colour travels as a token whose own alpha is 0; the theme
        // the map is drawn in resolves it when the stroke is painted.
        let accent = SystemColorRef::Accent.to_color_token();
        let mut cache = cache_at(52.5163, 13.3777, 14.0);
        cache.set_overlays(MapOverlayVec::from_vec(vec![MapOverlay::Polyline(
            MapPolyline::create(line(&[(52.5163, 13.3700), (52.5163, 13.3850)])).with_color(accent),
        )]));
        let dataset = RefAny::new(cache);
        let ret = with_virtual_view_info(800.0, 600.0, |info| {
            map_widget_render(dataset.clone(), info)
        });
        let OptionDom::Some(root) = &ret.dom else {
            panic!("a finite box renders");
        };
        let stroke = find(root, &has_path).expect("a line in the accent is drawn");
        // `with_css` gives the stroke node its own sheet, not inline style.
        let color = stroke
            .css
            .as_ref()
            .iter()
            .flat_map(|sheet| sheet.iter_inline_properties())
            .find_map(|(p, _)| match p {
                CssProperty::BorderTopColor(v) => v.get_property().map(|c| c.inner),
                _ => None,
            });
        assert_eq!(color, Some(accent), "its stroke is the accent's token");
    }
}
