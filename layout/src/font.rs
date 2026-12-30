//! Font parsing, metrics extraction, and subsetting.
//!
//! This module provides the core font infrastructure for text layout and PDF generation:
//! - `loading`: System font cache construction and font reload errors
//! - `mock`: Mock font implementation for testing without real font files
//! - `parsed`: Full font parsing via allsorts (outlines, metrics, shaping tables, subsetting)

#![cfg(feature = "font_loading")]

use azul_css::{AzString, U8Vec};
use rust_fontconfig::{FcFontCache, OwnedFontSource};

pub mod loading {
    #![cfg(feature = "std")]
    #![cfg(feature = "font_loading")]
    #![cfg_attr(not(feature = "std"), no_std)]

    use std::io::Error as IoError;

    use azul_css::{AzString, StringVec, U8Vec};
    use rust_fontconfig::{FcFallbackConfig, FcFontCache, GenericFamily, OperatingSystem};

    #[cfg(not(miri))]
    #[must_use]
    pub fn build_font_cache() -> FcFontCache {
        let cache = FcFontCache::build();
        use_browser_generic_families(&cache);
        cache
    }

    #[cfg(miri)]
    pub fn build_font_cache() -> FcFontCache {
        FcFontCache::default()
    }

    /// The generic families as Chrome resolves them, where rust-fontconfig's
    /// per-OS tables say otherwise (user ruling 2026-10-03: Chrome is the
    /// reference - azul changes, the widgets' CSS keeps their look).
    ///
    /// - macOS / iOS: `sans-serif` is Helvetica (Blink's default font
    ///   settings); the crate lists Helvetica Neue first. Helvetica moves to
    ///   the front, the rest keep their order behind it.
    ///
    /// - every OS: `system-ui` is the font the OS draws its own UI in (user,
    ///   SYSUI8: "the fonts in the System Settings panel"), the ONE list
    ///   azul's `system:ui` role draws with too - `SystemFontType::Ui`'s
    ///   chain (css/src/system.rs): "System Font" (San Francisco, SFNS.ttf)
    ///   on macOS / iOS, Segoe UI Variable on Windows (the Windows 11
    ///   Settings font; Chrome's `system-ui` is the older message font
    ///   "Segoe UI"), Roboto on Android. On Linux a `system-ui` alias of the
    ///   desktop's fontconfig stays first and the list follows it; the
    ///   desktop's own font setting goes before both at runtime
    ///   ([`use_system_ui_font`]).
    ///
    /// - every OS: a named family the machine lacks draws in a
    ///   metric-compatible face, as Chrome does through fontconfig's metric
    ///   aliases: Arial in Liberation Sans or Arimo, Times New Roman in
    ///   Liberation Serif or Tinos, Courier New in Liberation Mono or Cousine
    ///   ([`METRIC_COMPATIBLE`]). They share their advances and line
    ///   heights, so a page set in Arial keeps its line breaks and its line
    ///   heights on Linux. A substitution the system configured stays first.
    ///
    /// Everything else stays: `serif` and `monospace` already resolve to
    /// Chrome's faces on macOS (Times, Menlo - measured), and on Linux the
    /// desktop's fontconfig `<alias>` decides for both engines. Idempotent.
    pub fn browser_generic_families(config: &mut FcFallbackConfig, os: OperatingSystem) {
        for (family, twins) in METRIC_COMPATIBLE {
            let substitutes = config
                .substitutions
                .entry(rust_fontconfig::utils::normalize_family_name(family))
                .or_default();
            for twin in *twins {
                if !substitutes.iter().any(|f| f.eq_ignore_ascii_case(twin)) {
                    substitutes.push((*twin).to_string());
                }
            }
        }
        if matches!(os, OperatingSystem::MacOS | OperatingSystem::IOS) {
            let sans = config
                .generic_families
                .entry(GenericFamily::SansSerif)
                .or_default();
            sans.retain(|family| !family.eq_ignore_ascii_case("Helvetica"));
            sans.insert(0, String::from("Helvetica"));
        }
        if let Some(platform) = platform_of(os) {
            let ui = azul_css::system::SystemFontType::Ui.get_fallback_chain(&platform);
            let system_ui = config
                .generic_families
                .entry(GenericFamily::SystemUi)
                .or_default();
            if os == OperatingSystem::Linux {
                for family in ui {
                    if !system_ui.iter().any(|f| f.eq_ignore_ascii_case(family)) {
                        system_ui.push(family.to_string());
                    }
                }
            } else {
                *system_ui = ui.into_iter().map(String::from).collect();
            }
        }
    }

    /// The faces drawn in place of a family that is not installed, each
    /// with the family's advances and vertical metrics (fontconfig's
    /// `30-metric-aliases.conf`, which is what Chrome on Linux follows).
    pub static METRIC_COMPATIBLE: &[(&str, &[&str])] = &[
        ("Arial", &["Liberation Sans", "Arimo", "Albany AMT"]),
        ("Arial Narrow", &["Liberation Sans Narrow"]),
        (
            "Helvetica",
            &["Arial", "Nimbus Sans", "Nimbus Sans L", "TeX Gyre Heros", "Liberation Sans", "Arimo"],
        ),
        ("Times New Roman", &["Liberation Serif", "Tinos", "Thorndale AMT"]),
        (
            "Times",
            &["Times New Roman", "Nimbus Roman", "TeX Gyre Termes", "Liberation Serif", "Tinos"],
        ),
        ("Courier New", &["Liberation Mono", "Cousine", "Cumberland AMT"]),
        (
            "Courier",
            &["Courier New", "Nimbus Mono PS", "TeX Gyre Cursor", "Liberation Mono", "Cousine"],
        ),
        ("Calibri", &["Carlito"]),
        ("Cambria", &["Caladea"]),
        ("Georgia", &["Gelasio"]),
    ];

    /// The css crate's `Platform` whose system font chains describe `os`
    /// (the Linux desktop does not change the UI font chain). `None` for
    /// wasm: no OS UI font there.
    const fn platform_of(os: OperatingSystem) -> Option<azul_css::system::Platform> {
        use azul_css::system::{DesktopEnvironment, Platform};
        Some(match os {
            OperatingSystem::MacOS => Platform::MacOs,
            OperatingSystem::IOS => Platform::Ios,
            OperatingSystem::Windows => Platform::Windows,
            OperatingSystem::Linux => Platform::Linux(DesktopEnvironment::Gnome),
            OperatingSystem::Android => Platform::Android,
            OperatingSystem::Wasm => return None,
        })
    }

    /// `family` - the desktop's own UI font setting, azul's detected
    /// `SystemStyle::fonts.ui_font` (GNOME's / KDE's font) - first in the
    /// `system-ui` list of `config`, once; the rest keep their order. A
    /// blank name changes nothing.
    pub fn prefer_system_ui_font(config: &mut FcFallbackConfig, family: &str) {
        let family = family.trim();
        if family.is_empty() {
            return;
        }
        let inherited = config.generic_candidates(GenericFamily::SystemUi).to_vec();
        let system_ui = config
            .generic_families
            .entry(GenericFamily::SystemUi)
            .or_insert(inherited);
        system_ui.retain(|f| !f.eq_ignore_ascii_case(family));
        system_ui.insert(0, family.to_string());
    }

    /// What [`check_system_ui_font`] found.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum SystemUiFontCheck {
        /// The system UI font of the platform is a scanned font.
        Found,
        /// The first family of the platform's UI font list (the desktop's own font on Linux) is
        /// in no scanned font - the name is carried -: `system-ui` resolves to the rest of its
        /// list, or to the generic fallbacks, so UI text is set in another font than the one the
        /// platform draws its UI in.
        PrimaryMissing(String),
    }

    /// Whether the system UI font of the platform is in `cache`.
    ///
    /// Text in `system:ui` or `system-ui` is set in the `system-ui` generic family, which the
    /// cache resolves through its list for the platform ([`browser_generic_families`]): "System
    /// Font" (San Francisco) then Helvetica Neue on macOS, Segoe UI Variable on Windows, the
    /// desktop's own font before the list on Linux ([`use_system_ui_font`], `detected`). That is
    /// what is checked, by the first family of the list: the family the OS reports for its UI
    /// font is no name to look up on every platform - macOS answers `.AppleSystemUIFont`, the
    /// private alias CoreText has for San Francisco, which the name table of `SFNS.ttf` does not
    /// carry - so `detected` is looked up only where it joins the list (Linux).
    #[must_use]
    pub fn check_system_ui_font(
        cache: &FcFontCache,
        detected: &str,
        os: OperatingSystem,
    ) -> SystemUiFontCheck {
        use rust_fontconfig::FcPattern;

        let primary = if os == OperatingSystem::Linux && !detected.trim().is_empty() {
            Some(detected.trim().to_string())
        } else {
            platform_of(os).and_then(|platform| {
                azul_css::system::SystemFontType::Ui
                    .get_fallback_chain(&platform)
                    .first()
                    .map(|family| (*family).to_string())
            })
        };
        if let Some(primary) = primary {
            let pattern = FcPattern {
                name: Some(primary.clone()),
                ..Default::default()
            };
            if cache.query(&pattern, &mut Vec::new()).is_none() {
                return SystemUiFontCheck::PrimaryMissing(primary);
            }
        }
        SystemUiFontCheck::Found
    }

    /// [`prefer_system_ui_font`] applied to `cache` (shared state, as
    /// [`use_browser_generic_families`]); a no-op when the font is first
    /// already, so the memoized chains survive. The dll calls it on Linux
    /// with the detected desktop font at the first layout.
    pub fn use_system_ui_font(cache: &FcFontCache, family: &str) {
        let current = cache.fallback_config();
        let mut config = current.clone();
        prefer_system_ui_font(&mut config, family);
        if config != current {
            let _ = cache.set_fallback_config(config);
        }
    }

    /// [`browser_generic_families`] for this platform, applied to `cache`
    /// (its state is shared: every clone and a registry's snapshots see
    /// it). A no-op where the cache already resolves that way, so building
    /// a window over a shared cache does not drop its memoized chains
    /// (`set_fallback_config` clears them). THE one call: `build_font_cache`,
    /// every `FontManager` (so every `LayoutWindow`), and the dll's font
    /// registry (`App::create`).
    pub fn use_browser_generic_families(cache: &FcFontCache) {
        let current = cache.fallback_config();
        let mut config = current.clone();
        browser_generic_families(&mut config, OperatingSystem::current());
        if config != current {
            let _ = cache.set_fallback_config(config);
        }
    }

    #[derive(Debug)]
    pub enum FontReloadError {
        Io(IoError, AzString),
        FontNotFound(AzString),
        FontLoadingNotActive(AzString),
    }

    impl Clone for FontReloadError {
        fn clone(&self) -> Self {
            use self::FontReloadError::{FontLoadingNotActive, FontNotFound, Io};
            match self {
                Io(err, path) => Io(IoError::new(err.kind(), "Io Error"), path.clone()),
                FontNotFound(id) => FontNotFound(id.clone()),
                FontLoadingNotActive(id) => FontLoadingNotActive(id.clone()),
            }
        }
    }

    azul_core::impl_display!(FontReloadError, {
        Io(err, path_buf) => format!("Could not load \"{}\" - IO error: {}", path_buf.as_str(), err),
        FontNotFound(id) => format!("Could not locate system font: \"{:?}\" found", id),
        FontLoadingNotActive(id) => format!("Could not load system font: \"{:?}\": crate was not compiled with --features=\"font_loading\"", id)
    });
}
pub mod mock {
    //! Mock font implementation for testing text layout.
    //!
    //! Provides a `MockFont` that simulates font behavior without requiring
    //! actual font files, useful for unit testing text layout functionality.

    use std::collections::BTreeMap;

    use crate::text3::cache::LayoutFontMetrics;

    /// A mock font implementation for testing text layout without real fonts.
    ///
    /// This allows testing text shaping, layout, and rendering code paths
    /// without needing to load actual TrueType/OpenType font files.
    #[derive(Debug, Clone)]
    pub struct MockFont {
        /// Font metrics (ascent, descent, etc.).
        pub font_metrics: LayoutFontMetrics,
        /// Width of the space character in font units.
        pub space_width: Option<usize>,
        /// Horizontal advance widths keyed by glyph ID.
        pub glyph_advances: BTreeMap<u16, u16>,
        /// Glyph bounding box sizes (width, height) keyed by glyph ID.
        pub glyph_sizes: BTreeMap<u16, (i32, i32)>,
        /// Unicode codepoint to glyph ID mapping.
        pub glyph_indices: BTreeMap<u32, u16>,
    }

    impl MockFont {
        /// Creates a new `MockFont` with the given font metrics.
        #[must_use]
        pub const fn new(font_metrics: LayoutFontMetrics) -> Self {
            Self {
                font_metrics,
                space_width: Some(10),
                glyph_advances: BTreeMap::new(),
                glyph_sizes: BTreeMap::new(),
                glyph_indices: BTreeMap::new(),
            }
        }

        /// Sets the space character width.
        #[must_use]
        pub const fn with_space_width(mut self, width: usize) -> Self {
            self.space_width = Some(width);
            self
        }

        /// Adds a horizontal advance value for a glyph.
        #[must_use]
        pub fn with_glyph_advance(mut self, glyph_index: u16, advance: u16) -> Self {
            self.glyph_advances.insert(glyph_index, advance);
            self
        }

        /// Adds a bounding box size for a glyph.
        #[must_use]
        pub fn with_glyph_size(mut self, glyph_index: u16, size: (i32, i32)) -> Self {
            self.glyph_sizes.insert(glyph_index, size);
            self
        }

        /// Adds a Unicode codepoint to glyph ID mapping.
        #[must_use]
        pub fn with_glyph_index(mut self, unicode: u32, index: u16) -> Self {
            self.glyph_indices.insert(unicode, index);
            self
        }
    }
}

pub mod parsed {
    use core::fmt;
    use std::{collections::BTreeMap, sync::Arc};

    use allsorts::{
        binary::read::ReadScope,
        font_data::FontData,
        layout::{GDEFTable, LayoutCache, LayoutCacheData, GPOS, GSUB},
        outline::{OutlineBuilder, OutlineSink},
        pathfinder_geometry::{line_segment::LineSegment2F, vector::Vector2F},
        subset::{subset as allsorts_subset, whole_font, CmapTarget, SubsetProfile},
        tables::{
            cmap::owned::CmapSubtable as OwnedCmapSubtable,
            glyf::{
                GlyfVisitorContext, Glyph, LocaGlyf, Point, VariableGlyfContext,
                VariableGlyfContextStore,
            },
            kern::owned::KernTable,
            FontTableProvider, HheaTable, MaxpTable,
        },
        tag,
    };
    use azul_core::resources::{
        GlyphOutline, GlyphOutlineOperation, OutlineCubicTo, OutlineLineTo, OutlineMoveTo,
        OutlineQuadTo, OwnedGlyphBoundingBox,
    };
    use azul_css::props::basic::FontMetrics as CssFontMetrics;

    // Mock font module for testing
    pub use crate::font::mock::MockFont;
    use crate::glyph_parts::{size_of_cff, size_of_glyf, Room, Size};
    use crate::text3::cache::LayoutFontMetrics;

    /// Cached GSUB table for glyph substitution operations.
    pub type GsubCache = Arc<LayoutCacheData<GSUB>>;
    /// Cached GPOS table for glyph positioning operations.
    pub type GposCache = Arc<LayoutCacheData<GPOS>>;

    /// A face's AAT `trak` table, its NORMAL track (track value 0): how far
    /// the face's designer opens or closes the spacing at each point size.
    ///
    /// Apple's system faces carry one (`SFNS.ttf` - San Francisco - and its
    /// italic, SF Compact / Rounded / Hebrew / ..., New York, Apple Color
    /// Emoji). CoreText adds the value at the font size to every glyph's
    /// advance, and Chrome's `system-ui` measures the same: SF at 16px is -40
    /// units per glyph, at 28px +28 (SYSUI8, "Hello world agenda" 139.15px
    /// in both). Helvetica, Helvetica Neue, Menlo and every other face
    /// without the table are untouched (CoreText's width = their advances).
    #[derive(Debug, Clone, PartialEq)]
    pub struct Tracking {
        /// `(point size, tracking in font units)`, by ascending size.
        pub sizes: Vec<(f32, i16)>,
    }

    impl Tracking {
        /// The normal track of a `trak` table's horizontal data. `None` when
        /// the table has no horizontal data or no track 0, or does not parse.
        /// (Offsets count from the start of the table: Apple's TrueType
        /// Reference, `trak`.)
        #[allow(clippy::cast_precision_loss)] // a 16.16 point size into f32
        #[must_use]
        pub fn parse(trak: &[u8]) -> Option<Self> {
            let table = ReadScope::new(trak);
            let mut header = table.ctxt();
            let _version = header.read_u32be().ok()?;
            let _format = header.read_u16be().ok()?;
            let horiz_offset = usize::from(header.read_u16be().ok()?);
            if horiz_offset == 0 {
                return None;
            }
            let mut data = table.offset(horiz_offset).ctxt();
            let n_tracks = data.read_u16be().ok()?;
            let n_sizes = usize::from(data.read_u16be().ok()?);
            let size_table_offset = usize::try_from(data.read_u32be().ok()?).ok()?;
            if n_sizes == 0 {
                return None;
            }
            let mut normal_values = None;
            for _ in 0..n_tracks {
                let track = data.read_i32be().ok()?;
                let _name_index = data.read_u16be().ok()?;
                let values_offset = usize::from(data.read_u16be().ok()?);
                if track == 0 {
                    normal_values = Some(values_offset);
                }
            }
            let mut size_table = table.offset(size_table_offset).ctxt();
            let mut values = table.offset(normal_values?).ctxt();
            let mut sizes = Vec::with_capacity(n_sizes);
            for _ in 0..n_sizes {
                let size = size_table.read_i32be().ok()? as f32 / 65536.0;
                let value = values.read_i16be().ok()?;
                sizes.push((size, value));
            }
            sizes.sort_by(|a, b| a.0.total_cmp(&b.0));
            Some(Self { sizes })
        }

        /// The tracking at `size` (CSS px, which are CoreText's points) in
        /// font units: linear between the two table sizes around it, the end
        /// value beyond the first or last size.
        #[must_use]
        pub fn at(&self, size: f32) -> f32 {
            let Some(&(first_size, first)) = self.sizes.first() else {
                return 0.0;
            };
            if size.is_nan() || size <= first_size {
                return f32::from(first);
            }
            for pair in self.sizes.windows(2) {
                let (s0, v0) = pair[0];
                let (s1, v1) = pair[1];
                if size <= s1 {
                    if s1 <= s0 {
                        return f32::from(v1);
                    }
                    let t = (size - s0) / (s1 - s0);
                    return f32::from(v0) + t * (f32::from(v1) - f32::from(v0));
                }
            }
            self.sizes.last().map_or(0.0, |&(_, v)| f32::from(v))
        }
    }

    /// Monotonic-clock nanos since process start. Used to timestamp
    /// `ParsedFont.last_used` for LRU eviction. Cheap (single
    /// `Instant::now`); resolution is plenty fine for "did this
    /// face get touched in the last N seconds" decisions. Exposed
    /// `pub(crate)` so `FontManager::evict_unused` reads from the
    /// same clock as `last_used` writes.
    #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn monotonic_now_nanos() -> u64 {
        // Safe: `Instant::elapsed` against the same launch instant is
        // monotonic and never overflows in any realistic process
        // lifetime (>500 years).
        use std::{sync::OnceLock, time::Instant};
        static LAUNCH: OnceLock<Instant> = OnceLock::new();
        let start = LAUNCH.get_or_init(Instant::now);
        start.elapsed().as_nanos() as u64
    }

    /// On browser wasm `std::time::Instant::now()` panics ("time not
    /// implemented on this platform") — it took the whole printpdf wasm demo
    /// down with it on the first shaped glyph: every `last_used` store on a
    /// font touch aborted the module. LRU eviction only needs *ordering*, not
    /// wall time, and a shared atomic counter is exactly as monotonic.
    #[cfg(target_family = "wasm")]
    pub(crate) fn monotonic_now_nanos() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        // KEPT process-wide (browser wasm only): the stand-in for the clock the platform lacks;
        // the parsed fonts it stamps are shared by every window, so their "last used" order is
        // the process's.
        static TICK: AtomicU64 = AtomicU64::new(1);
        TICK.fetch_add(1, Ordering::Relaxed)
    }

    /// Where a font table's raw bytes are kept (A8-37): a range of the face's
    /// source bytes (`ParsedFont::original_bytes`), which every constructor
    /// attaches and which hold the very bytes the face was parsed from, or -
    /// where the table provider hands out a copy (a WOFF font's tables are
    /// unpacked) - that copy. GSUB and GPOS were copied out of the source for
    /// every face loaded (tens of KiB to megabytes for a CJK face) and kept
    /// for the face's life, next to the source they came from.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(crate) enum TableBytes {
        InSource { offset: usize, len: usize },
        Owned(Vec<u8>),
    }

    impl TableBytes {
        /// Where `table`, as a table provider over `source` handed it out,
        /// is kept: its range of `source` when it is borrowed from it,
        /// otherwise the copy.
        fn of(table: std::borrow::Cow<'_, [u8]>, source: &[u8]) -> Self {
            if let std::borrow::Cow::Borrowed(slice) = &table {
                let offset = (slice.as_ptr() as usize).checked_sub(source.as_ptr() as usize);
                let fits = |o: &usize| o.checked_add(slice.len()).is_some_and(|end| end <= source.len());
                if let Some(offset) = offset.filter(fits) {
                    return Self::InSource {
                        offset,
                        len: slice.len(),
                    };
                }
            }
            Self::Owned(table.into_owned())
        }
    }

    /// Glyph-outline decoder state. See the
    /// [`ParsedFont::loca_glyf`] field docs for the full description.
    #[derive(Clone)]
    pub(crate) enum LocaGlyfState {
        /// Ready to decode immediately, or known to have no outline
        /// data. `None` covers both CFF fonts and fonts where the
        /// loca+glyf parse failed.
        ///
        /// This variant *cannot* be evicted by
        /// [`crate::text3::cache::FontManager::evict_unused`]: there
        /// are no source bytes retained to re-decode from. The eager
        /// `from_bytes` path (tests, `with_source_bytes` PDF callers)
        /// produces this variant.
        Loaded(Option<Arc<std::sync::Mutex<LocaGlyf>>>),
        /// Font bytes retained for lazy `LocaGlyf` construction.
        ///
        /// `loaded` is `Mutex<Option<…>>` (not `OnceLock`) so an
        /// idle eviction can clear it back to `None`; the next
        /// `get_or_decode_glyph` will re-parse from `bytes`. Two-step
        /// double-check pattern in `resolve_loca_glyf` keeps the
        /// expensive `LocaGlyf::load` outside the critical section.
        Deferred {
            bytes: Arc<rust_fontconfig::FontBytes>,
            font_index: usize,
            loaded: Arc<std::sync::Mutex<Option<Arc<std::sync::Mutex<LocaGlyf>>>>>,
        },
    }

    /// Adapter that collects allsorts outline commands into our `GlyphOutline` format.
    ///
    /// Implements `OutlineSink` so it can be passed to `GlyfVisitorContext::visit()`.
    /// This handles composite glyph resolution, transforms, and variable font
    /// deltas automatically via allsorts internals.
    struct GlyphOutlineCollector {
        contours: Vec<GlyphOutline>,
        current_contour: Vec<GlyphOutlineOperation>,
    }

    impl GlyphOutlineCollector {
        const fn new() -> Self {
            Self {
                contours: Vec::new(),
                current_contour: Vec::new(),
            }
        }

        fn into_outlines(mut self) -> Vec<GlyphOutline> {
            if !self.current_contour.is_empty() {
                self.contours.push(GlyphOutline {
                    operations: std::mem::take(&mut self.current_contour).into(),
                });
            }
            self.contours
        }
    }

    impl OutlineSink for GlyphOutlineCollector {
        #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/
                                                   // debug-marker cast
        fn move_to(&mut self, to: Vector2F) {
            if !self.current_contour.is_empty() {
                self.contours.push(GlyphOutline {
                    operations: std::mem::take(&mut self.current_contour).into(),
                });
            }
            self.current_contour
                .push(GlyphOutlineOperation::MoveTo(OutlineMoveTo {
                    x: to.x() as i16,
                    y: to.y() as i16,
                }));
        }

        #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/
                                                   // debug-marker cast
        fn line_to(&mut self, to: Vector2F) {
            self.current_contour
                .push(GlyphOutlineOperation::LineTo(OutlineLineTo {
                    x: to.x() as i16,
                    y: to.y() as i16,
                }));
        }

        #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/
                                                   // debug-marker cast
        fn quadratic_curve_to(&mut self, ctrl: Vector2F, to: Vector2F) {
            self.current_contour
                .push(GlyphOutlineOperation::QuadraticCurveTo(OutlineQuadTo {
                    ctrl_1_x: ctrl.x() as i16,
                    ctrl_1_y: ctrl.y() as i16,
                    end_x: to.x() as i16,
                    end_y: to.y() as i16,
                }));
        }

        #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/
                                                   // debug-marker cast
        fn cubic_curve_to(&mut self, ctrl: LineSegment2F, to: Vector2F) {
            self.current_contour
                .push(GlyphOutlineOperation::CubicCurveTo(OutlineCubicTo {
                    ctrl_1_x: ctrl.from_x() as i16,
                    ctrl_1_y: ctrl.from_y() as i16,
                    ctrl_2_x: ctrl.to_x() as i16,
                    ctrl_2_y: ctrl.to_y() as i16,
                    end_x: to.x() as i16,
                    end_y: to.y() as i16,
                }));
        }

        fn close(&mut self) {
            self.current_contour.push(GlyphOutlineOperation::ClosePath);
            self.contours.push(GlyphOutline {
                operations: std::mem::take(&mut self.current_contour).into(),
            });
        }
    }

    /// Whether a face of the family `family_name` (the name table's family,
    /// ID 16 else ID 1) gets the browsers' macOS ascent boost
    /// ([`LayoutFontMetrics::browser_ascent_boost`]).
    ///
    /// Chrome and Safari on Apple platforms add `floor((A + D) * 0.15 +
    /// 0.5)` to the rounded ascent of EXACTLY the families Times, Helvetica
    /// and Courier, "to closely match the vertical metrics of their Microsoft
    /// counterparts that are the de facto web standard" (Blink
    /// `FontMetrics::AscentDescentWithHacks` under `IS_APPLE`, comparing
    /// `FontFamilyName()` with `kTimes` / `kHelvetica` / `kCourier`; `WebKit`
    /// `SimpleFontData::platformInit`). It is a name list in both engines,
    /// not a metrics rule standing in for one: Apple's Helvetica (hhea 1577
    /// / -471 / 0, no `USE_TYPO_METRICS`) has a `normal` line of exactly 1em
    /// otherwise, and a mail written for `Helvetica, Arial` lost 2px per
    /// 16px line against Chrome. Helvetica Neue, Times New Roman and Courier
    /// New are other families and keep their metrics; on other platforms
    /// Chrome does not do it, and neither does azul. The boost itself is
    /// applied to the ROUNDED pixel metrics
    /// ([`LayoutFontMetrics::line_metrics_px`]): in font units it rounds
    /// differently (16px Helvetica 18.4px instead of Chrome's 18px).
    #[must_use]
    pub fn browser_ascent_boost(family_name: Option<&str>) -> bool {
        cfg!(any(target_os = "macos", target_os = "ios"))
            && matches!(family_name, Some("Times" | "Helvetica" | "Courier"))
    }

    /// Parsed font data with all required tables for text layout and PDF generation.
    ///
    /// This struct holds the parsed representation of a TrueType/OpenType font,
    /// including glyph outlines, metrics, and shaping tables. It's used for:
    /// - Text layout (via GSUB/GPOS tables)
    /// - Glyph rendering (via glyf/CFF outlines)
    /// - PDF font embedding (via font metrics and subsetting)
    pub struct ParsedFont {
        /// Hash of the font bytes for caching and equality checks.
        pub hash: u64,
        /// Layout-specific font metrics (ascent, descent, line gap).
        pub font_metrics: LayoutFontMetrics,
        /// PDF-specific detailed font metrics from HEAD, HHEA, OS/2 tables.
        pub pdf_font_metrics: PdfFontMetrics,
        /// Total number of glyphs in the font (from maxp table).
        pub num_glyphs: u16,
        /// Horizontal header table (hhea) containing global horizontal metrics.
        pub hhea_table: HheaTable,
        /// Offset+length into `original_bytes` for hmtx table (lazy: no copy).
        pub hmtx_range: (usize, usize),
        /// Offset+length into `original_bytes` for vmtx table (lazy: no copy).
        pub vmtx_range: (usize, usize),
        /// Vertical header table (vhea), same format as hhea. None if font has no vertical
        /// metrics.
        pub vhea_table: Option<HheaTable>,
        /// Maximum profile table (maxp) containing glyph count and memory hints.
        pub maxp_table: MaxpTable,
        /// Where the raw GSUB table is (tens of KiB to megabytes), so the
        /// parsed `GsubCache` can be built on first shape call instead of
        /// up-front. Access via [`ParsedFont::gsub`] — that getter populates
        /// `gsub_cache_lazy` via `OnceLock` and returns a borrow. A range of
        /// the source bytes where the table provider hands out a borrowed
        /// slice ([`TableBytes`]).
        pub(crate) gsub_bytes: Option<TableBytes>,
        /// Lazy GSUB cache: populated on first [`ParsedFont::gsub`] call.
        /// `None` means "font has no GSUB table" *after* init attempt;
        /// the `OnceLock` wrapper distinguishes "not yet initialised"
        /// from "initialised to None".
        pub(crate) gsub_cache_lazy: std::sync::OnceLock<Option<GsubCache>>,
        /// Where the raw GPOS table is. Same lazy-parse arrangement as
        /// `gsub_bytes` — see [`ParsedFont::gpos`].
        pub(crate) gpos_bytes: Option<TableBytes>,
        /// Lazy GPOS cache, populated on first [`ParsedFont::gpos`] call.
        pub(crate) gpos_cache_lazy: std::sync::OnceLock<Option<GposCache>>,
        /// Glyph definition table (GDEF) for glyph classification.
        pub opt_gdef_table: Option<Arc<GDEFTable>>,
        /// Legacy kerning table (kern) for fonts without GPOS.
        pub opt_kern_table: Option<Arc<KernTable>>,
        /// Monotonic-clock nanos at the most recent
        /// [`ParsedFont::get_or_decode_glyph`] / `gsub()` / `gpos()`
        /// call. `0` means "never touched". Used by
        /// [`crate::text3::cache::FontManager::evict_unused`] to
        /// decide which `LocaGlyfState::Deferred` faces to release.
        pub(crate) last_used: Arc<std::sync::atomic::AtomicU64>,
        /// `true` if this font is a variable font (carries a `gvar`
        /// table). Cached at parse time so [`decode_glyph_inner`]
        /// can short-circuit the variable-context construction for
        /// the common non-variable case. Variable-glyph delta
        /// application requires the source bytes to be retained,
        /// so it only fires on the `LocaGlyfState::Deferred` path.
        pub(crate) is_variable_font: bool,
        /// The face's `trak` normal track ([`Tracking`]), added to every
        /// glyph's advance at the font size when shaping. `None` for the
        /// faces without the table (all but Apple's system faces).
        pub tracking: Option<Arc<Tracking>>,
        /// Lazy outline cache. Populated on first
        /// [`ParsedFont::get_or_decode_glyph`] call per `gid`; entries
        /// are wrapped in `Arc` so callers can hold them without
        /// keeping the lock. The space glyph (and `.notdef` when
        /// present) are pre-inserted by `from_bytes_internal` so the
        /// shaper's cmap-miss path has something to render without
        /// racing with a decode.
        ///
        /// Tests that previously walked the public `glyph_records_decoded`
        /// `BTreeMap` field now call
        /// [`ParsedFont::prime_glyph_cache`] (decodes every glyph into
        /// this cache) followed by
        /// [`ParsedFont::for_each_decoded_glyph`] /
        /// [`ParsedFont::glyph_cache_snapshot`] to walk the result.
        // [az-web-lift] queue RwLock spins in lock_contended in single-threaded lifted wasm
        // (only the pure-Rust queue RwLock is lifted; Mutex is Leaf-stubbed). Reuse
        // rust_fontconfig::StLock (no-atomic single-threaded bypass). One of the 3 RwLocks total.
        pub(crate) glyph_cache: Arc<rust_fontconfig::StLock<BTreeMap<u16, Arc<OwnedGlyph>>>>,
        /// How much more `glyph_cache` and the decoder take in.
        pub(crate) glyph_room: Arc<Room>,
        /// Glyph outline decoder state.
        ///
        /// - `Loaded(Some(arc))`: `LocaGlyf` is already loaded (owning its own `Box<[u8]>` copy of
        ///   the loca+glyf tables) and ready to decode glyphs. Produced by the eager `from_bytes`
        ///   constructor path (tests).
        /// - `Loaded(None)`: the font has no usable loca+glyf (CFF, or a parse failure). Glyph
        ///   outlines won't decode; the hmtx advance fallback fills in the blanks.
        /// - `Deferred`: we retain an `Arc<[u8]>` to the full font file and the `font_index`; the
        ///   first `get_or_decode_glyph` call parses a fresh `FontData` / `TableProvider` from
        ///   those bytes and loads `LocaGlyf`, storing the result in the `OnceLock`. Fonts that
        ///   get resolved into a chain but are never actually rasterized pay zero decode cost —
        ///   this is the big win for pages like `excel.html` where 20+ fallback faces load but
        ///   only a handful are touched.
        pub(crate) loca_glyf: LocaGlyfState,
        /// Cached width of the space character in font units.
        pub space_width: Option<usize>,
        /// Character-to-glyph mapping (cmap subtable).
        pub cmap_subtable: Option<OwnedCmapSubtable>,
        /// Mock font data for testing (replaces real font behavior).
        pub mock: Option<Box<MockFont>>,
        /// Reverse mapping: `glyph_id` -> cluster text (handles ligatures like "fi").
        pub reverse_glyph_cache: BTreeMap<u16, String>,
        /// Original font bytes — only retained for callers that need to
        /// reconstruct or subset the font (PDF export). Layout / shaping /
        /// raster never read this, so `ParsedFont::from_bytes` leaves it
        /// as `None` by default and callers opt in via
        /// [`ParsedFont::with_source_bytes`]. Shared across faces of the
        /// same `.ttc` via the `Arc<FontBytes>` that
        /// [`rust_fontconfig::FcFontCache::get_font_bytes`] returns —
        /// for disk fonts the backing is an mmap so untouched pages
        /// don't count toward RSS.
        pub original_bytes: Option<Arc<rust_fontconfig::FontBytes>>,
        /// Font index within collection (0 for single-font files).
        pub original_index: usize,
        /// GID to CID mapping for CFF fonts (required for PDF embedding).
        pub index_to_cid: BTreeMap<u16, u16>,
        /// Font type (TrueType outlines or OpenType CFF).
        pub font_type: FontType,
        /// PostScript font name from the NAME table.
        pub font_name: Option<String>,
        /// TrueType bytecode hinting instance (mutable interpreter state),
        /// read through [`ParsedFont::hint_instance`]. Wrapped in Mutex
        /// because hinting mutates internal state. Holds `None` for CFF
        /// fonts or fonts without hinting data.
        ///
        /// Built on first use from the retained source bytes, not at load:
        /// `HintInstance::new` copies `cvt`/`fpgm`/`prep`, allocates the
        /// interpreter and executes `fpgm`, and a face is only ever hinted
        /// when `TextSettings::hinting` says so (off by default on macOS), so a load
        /// paid that for every face of every chain for nothing.
        pub(crate) hint_slot:
            std::sync::OnceLock<Option<std::sync::Mutex<allsorts::hinting::HintInstance>>>,
    }

    impl Clone for ParsedFont {
        fn clone(&self) -> Self {
            Self {
                hash: self.hash,
                font_metrics: self.font_metrics,
                pdf_font_metrics: self.pdf_font_metrics,
                num_glyphs: self.num_glyphs,
                hhea_table: self.hhea_table.clone(),
                hmtx_range: self.hmtx_range,
                vmtx_range: self.vmtx_range,
                vhea_table: self.vhea_table.clone(),
                maxp_table: self.maxp_table.clone(),
                // OnceLock<T: Clone>: Clone preserves the init state, so
                // a clone of a parsed cache skips re-parse on first
                // access. The raw bytes we keep around for lazy init
                // are cloned too.
                gsub_bytes: self.gsub_bytes.clone(),
                gsub_cache_lazy: self.gsub_cache_lazy.clone(),
                gpos_bytes: self.gpos_bytes.clone(),
                gpos_cache_lazy: self.gpos_cache_lazy.clone(),
                opt_gdef_table: self.opt_gdef_table.clone(),
                opt_kern_table: self.opt_kern_table.clone(),
                // Share the lazy cache and loca_glyf across clones: cheap
                // Arc bump, amortises glyph decode across clones of the
                // same face.
                last_used: Arc::clone(&self.last_used),
                is_variable_font: self.is_variable_font,
                tracking: self.tracking.clone(),
                glyph_cache: Arc::clone(&self.glyph_cache),
                glyph_room: Arc::clone(&self.glyph_room),
                // `LocaGlyfState` is `Clone` — for `Loaded` this is an
                // `Arc::clone`; for `Deferred` it's an `Arc::clone` of
                // the bytes + the `OnceLock`, so a clone of a face
                // that's already decoded glyphs carries the decode.
                loca_glyf: self.loca_glyf.clone(),
                space_width: self.space_width,
                cmap_subtable: self.cmap_subtable.clone(),
                mock: self.mock.clone(),
                reverse_glyph_cache: self.reverse_glyph_cache.clone(),
                // Arc clone — O(1), just bumps refcount; no byte copy.
                original_bytes: self.original_bytes.clone(),
                original_index: self.original_index,
                index_to_cid: self.index_to_cid.clone(),
                font_type: self.font_type.clone(),
                font_name: self.font_name.clone(),
                // HintInstance has mutable interpreter state and is not Clone.
                // Clones are used for PDF/serialization where hinting isn't needed:
                // the slot is filled with `None`, so a clone never builds one.
                hint_slot: std::sync::OnceLock::from(None),
            }
        }
    }

    /// Distinguishes TrueType fonts from OpenType CFF fonts.
    ///
    /// This affects how glyph outlines are extracted and how the font
    /// is embedded in PDF documents.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum FontType {
        /// TrueType font with quadratic Bézier outlines in glyf table.
        TrueType,
        /// OpenType font with cubic Bézier outlines in CFF table.
        /// Contains the serialized CFF data for PDF embedding.
        OpenTypeCFF(Vec<u8>),
    }

    /// PDF-specific font metrics from HEAD, HHEA, and OS/2 tables.
    ///
    /// These metrics are used for PDF font descriptors and accurate
    /// text positioning in generated PDF documents.
    #[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
    #[repr(C)]
    pub struct PdfFontMetrics {
        // -- HEAD table fields --
        /// Font units per em-square (typically 1000 or 2048).
        pub units_per_em: u16,
        /// Font flags (italic, bold, fixed-pitch, etc.).
        pub font_flags: u16,
        /// Minimum x-coordinate across all glyphs.
        pub x_min: i16,
        /// Minimum y-coordinate across all glyphs.
        pub y_min: i16,
        /// Maximum x-coordinate across all glyphs.
        pub x_max: i16,
        /// Maximum y-coordinate across all glyphs.
        pub y_max: i16,

        // -- HHEA table fields --
        /// Typographic ascender (distance above baseline).
        pub ascender: i16,
        /// Typographic descender (distance below baseline, usually negative).
        pub descender: i16,
        /// Recommended line gap between lines of text.
        pub line_gap: i16,
        /// Maximum horizontal advance width across all glyphs.
        pub advance_width_max: u16,
        /// Caret slope rise for italic angle calculation.
        pub caret_slope_rise: i16,
        /// Caret slope run for italic angle calculation.
        pub caret_slope_run: i16,

        // -- OS/2 table fields (0 if table not present) --
        /// Average width of lowercase letters.
        pub x_avg_char_width: i16,
        /// Visual weight class (100-900, 400=normal, 700=bold).
        pub us_weight_class: u16,
        /// Visual width class (1-9, 5=normal).
        pub us_width_class: u16,
        /// Thickness of strikeout stroke in font units.
        pub y_strikeout_size: i16,
        /// Vertical position of strikeout stroke.
        pub y_strikeout_position: i16,
        /// `fsSelection`: bit 7 (`USE_TYPO_METRICS`) says the typographic
        /// metrics below are the ones to set lines with.
        pub fs_selection: u16,
        /// `sTypoAscender`, `sTypoDescender`, `sTypoLineGap`, `usWinAscent`
        /// and `usWinDescent` (OS/2 version 0; `None` without an OS/2 table
        /// or in a shortened legacy one).
        pub s_typo_ascender: Option<i16>,
        pub s_typo_descender: Option<i16>,
        pub s_typo_line_gap: Option<i16>,
        pub us_win_ascent: Option<u16>,
        pub us_win_descent: Option<u16>,
        /// `sxHeight` and `sCapHeight` (OS/2 version 2 and later).
        pub sx_height: Option<i16>,
        pub s_cap_height: Option<i16>,
        // -- POST table fields (0 if table not present or it names none) --
        /// `post` `underlinePosition`: where the face puts the top of an underline, in font units
        /// (negative below the baseline).
        pub underline_position: i16,
        /// `post` `underlineThickness`: how thick the face draws an underline, in font units.
        pub underline_thickness: i16,
    }

    impl Default for PdfFontMetrics {
        fn default() -> Self {
            Self::zero()
        }
    }

    impl PdfFontMetrics {
        /// Returns zeroed metrics with `units_per_em` set to 1000 (standard PostScript default)
        /// to avoid division-by-zero in scaling calculations.
        #[must_use]
        pub const fn zero() -> Self {
            Self {
                units_per_em: 1000,
                font_flags: 0,
                x_min: 0,
                y_min: 0,
                x_max: 0,
                y_max: 0,
                ascender: 0,
                descender: 0,
                line_gap: 0,
                advance_width_max: 0,
                caret_slope_rise: 0,
                caret_slope_run: 0,
                x_avg_char_width: 0,
                us_weight_class: 0,
                us_width_class: 0,
                y_strikeout_size: 0,
                y_strikeout_position: 0,
                fs_selection: 0,
                s_typo_ascender: None,
                s_typo_descender: None,
                s_typo_line_gap: None,
                us_win_ascent: None,
                us_win_descent: None,
                sx_height: None,
                s_cap_height: None,
                underline_position: 0,
                underline_thickness: 0,
            }
        }

        /// Whether the font's `fsSelection` sets `USE_TYPO_METRICS` (bit 7):
        /// lines are to be set with the typographic ascender, descender and
        /// line gap rather than the `hhea` ones.
        #[must_use]
        pub const fn use_typo_metrics(&self) -> bool {
            self.fs_selection & 0x0080 != 0
        }
    }

    /// Result of font subsetting operation.
    ///
    /// Contains the subsetted font bytes and a mapping from original
    /// glyph IDs to new glyph IDs in the subset.
    #[derive(Debug, Clone)]
    pub struct SubsetFont {
        /// The subsetted font file bytes (smaller than original).
        pub bytes: Vec<u8>,
        /// Mapping: original glyph ID -> (new subset glyph ID, source character).
        pub glyph_mapping: BTreeMap<u16, (u16, char)>,
    }

    impl SubsetFont {
        /// Return the changed text so that when rendering with the subset font (instead of the
        /// original) the renderer will end up at the same glyph IDs as if we used the original text
        /// on the original font
        #[must_use]
        pub fn subset_text(&self, text: &str) -> String {
            text.chars()
                .filter_map(|c| {
                    self.glyph_mapping.values().find_map(|(ngid, ch)| {
                        if *ch == c {
                            char::from_u32(u32::from(*ngid))
                        } else {
                            None
                        }
                    })
                })
                .collect()
        }
    }

    /// Hash-based equality: two fonts are considered equal if their content hash matches.
    /// This is a performance optimization — hash collisions are possible but vanishingly
    /// unlikely (~1/2^64).
    impl PartialEq for ParsedFont {
        fn eq(&self, other: &Self) -> bool {
            self.hash == other.hash
        }
    }

    impl Eq for ParsedFont {}

    const FONT_B64_START: &str = "data:font/ttf;base64,";

    impl serde::Serialize for ParsedFont {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use base64::Engine;
            let s = format!(
                "{FONT_B64_START}{}",
                base64::prelude::BASE64_STANDARD.encode(self.to_bytes(None).unwrap_or_default())
            );
            s.serialize(serializer)
        }
    }

    impl<'de> serde::Deserialize<'de> for ParsedFont {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            use base64::Engine;
            let s = String::deserialize(deserializer)?;
            let b64 = s
                .strip_prefix(FONT_B64_START)
                .and_then(|b| base64::prelude::BASE64_STANDARD.decode(b).ok());

            let mut warnings = Vec::new();
            Self::from_bytes(&b64.unwrap_or_default(), 0, &mut warnings).ok_or_else(|| {
                serde::de::Error::custom(format!("Font deserialization error: {warnings:?}"))
            })
        }
    }

    impl fmt::Debug for ParsedFont {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("ParsedFont")
                .field("hash", &self.hash)
                .field("font_metrics", &self.font_metrics)
                .field("num_glyphs", &self.num_glyphs)
                .field("hhea_table", &self.hhea_table)
                .field("hmtx_range", &format_args!("<{} bytes>", self.hmtx_range.1))
                .field("maxp_table", &self.maxp_table)
                .field(
                    "glyph_cache",
                    &format_args!(
                        "{} entries (lazy)",
                        self.glyph_cache.read().map_or(0, |m| m.len()),
                    ),
                )
                .field("space_width", &self.space_width)
                .field("cmap_subtable", &self.cmap_subtable)
                .finish_non_exhaustive()
        }
    }

    /// Warning or error message generated during font parsing.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct FontParseWarning {
        /// Severity level of this warning.
        pub severity: FontParseWarningSeverity,
        /// Human-readable description of the issue.
        pub message: String,
    }

    /// Severity level for font parsing warnings.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FontParseWarningSeverity {
        /// Informational message (not an error).
        Info,
        /// Warning that may affect font rendering.
        Warning,
        /// Error that prevents proper font usage.
        Error,
    }

    impl FontParseWarning {
        /// Creates an info-level message.
        #[must_use]
        pub const fn info(message: String) -> Self {
            Self {
                severity: FontParseWarningSeverity::Info,
                message,
            }
        }

        /// Creates a warning-level message.
        #[must_use]
        pub const fn warning(message: String) -> Self {
            Self {
                severity: FontParseWarningSeverity::Warning,
                message,
            }
        }

        /// Creates an error-level message.
        #[must_use]
        pub const fn error(message: String) -> Self {
            Self {
                severity: FontParseWarningSeverity::Error,
                message,
            }
        }
    }

    // WEB-LIFT FIX (2026-06-02): a `FontTableProvider` that scans the sfnt table directory
    // by hand from the raw font bytes. allsorts' `OffsetTableFontProvider` produces garbage
    // on the remill/web backend: (1) `ReadArray::read_item`'s nested-tuple `TableRecord` read
    // returns `table_tag = 0` for EVERY record (proven: tags[7]=0x0000 while the bytes there
    // are 0x68656164 'head'); (2) even a hand-rolled scan added to the *allsorts crate* sees a
    // bad `self.scope.data()` (the ReadScope fat-pointer mis-lifts through provider
    // construction, or allsorts-crate code lifts differently). This provider lives in
    // azul-layout — whose identical byte reads PROVABLY work (the `from_provider` probe read
    // num_tables=15 from these same `font_bytes`) — and reads the slice directly. KEEP.
    #[inline]
    fn manual_be16(d: &[u8], o: usize) -> u32 {
        (u32::from(d[o]) << 8) | u32::from(d[o + 1])
    }
    #[inline]
    fn manual_be32(d: &[u8], o: usize) -> u32 {
        (u32::from(d[o]) << 24)
            | (u32::from(d[o + 1]) << 16)
            | (u32::from(d[o + 2]) << 8)
            | u32::from(d[o + 3])
    }

    struct ManualTableProvider<'a> {
        data: &'a [u8],
        dir: usize, // byte offset of the first table record (offset-table base + 12)
        num: usize, // number of table records
    }

    impl<'a> ManualTableProvider<'a> {
        fn new(data: &'a [u8], font_index: usize) -> Option<Self> {
            if data.len() < 12 {
                return None;
            }
            let base = if manual_be32(data, 0) == 0x7474_6366 {
                // 'ttcf' (TrueType Collection): the font_index'th offset-table offset.
                let num_fonts = manual_be32(data, 8) as usize;
                if font_index >= num_fonts || 12 + font_index * 4 + 4 > data.len() {
                    return None;
                }
                manual_be32(data, 12 + font_index * 4) as usize
            } else {
                0 // single font: offset table at the start
            };
            if base + 12 > data.len() {
                return None;
            }
            Some(ManualTableProvider {
                data,
                dir: base + 12,
                num: manual_be16(data, base + 4) as usize,
            })
        }
    }

    impl FontTableProvider for ManualTableProvider<'_> {
        fn table_data(
            &self,
            tag: u32,
        ) -> Result<Option<std::borrow::Cow<'_, [u8]>>, allsorts::error::ParseError> {
            let mut i = 0;
            while i < self.num {
                let r = self.dir + i * 16;
                if r + 16 > self.data.len() {
                    break;
                }
                if manual_be32(self.data, r) == tag {
                    let off = manual_be32(self.data, r + 8) as usize;
                    let len = manual_be32(self.data, r + 12) as usize;
                    return Ok(off
                        .checked_add(len)
                        .filter(|&e| e <= self.data.len())
                        .map(|e| std::borrow::Cow::Borrowed(&self.data[off..e])));
                }
                i += 1;
            }
            Ok(None)
        }

        fn has_table(&self, tag: u32) -> bool {
            self.table_data(tag).ok().flatten().is_some()
        }

        fn table_tags(&self) -> Option<Vec<u32>> {
            // DIAG (REVERT): sentinel 0xFADE as tags[0] proves THIS provider ran; then
            // self.num pushes let me see if the usize field survived; then the real reads
            // show if self.data (slice field) survived the struct move through generics.
            let mut tags = Vec::with_capacity(self.num + 1);
            tags.push(0x0000_FADE);
            let mut i = 0;
            while i < self.num {
                let r = self.dir + i * 16;
                if r + 4 > self.data.len() {
                    break;
                }
                tags.push(manual_be32(self.data, r));
                i += 1;
            }
            Some(tags)
        }
    }

    impl allsorts::tables::SfntVersion for ManualTableProvider<'_> {
        fn sfnt_version(&self) -> u32 {
            let base = self.dir.saturating_sub(12);
            if base + 4 <= self.data.len() {
                manual_be32(self.data, base)
            } else {
                0
            }
        }
    }

    /// Which bytes of a font count for its number ([`ParsedFont::hash`]).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    enum Counts {
        /// All of them: a font held in memory, which can be anybody's (a letter or a page brings
        /// one). Two fonts that differ only in their letter shapes have two numbers.
        Whole,
        /// The length, the first and the last 4 KiB: a mapped file of this computer. Reading all
        /// of a 40 MiB collection would bring every page of it into memory.
        Ends,
    }

    impl Counts {
        /// What counts for a font whose bytes are held like this.
        fn of(bytes: &rust_fontconfig::FontBytes) -> Self {
            match bytes {
                rust_fontconfig::FontBytes::Owned(_) => Self::Whole,
                #[cfg(not(target_family = "wasm"))]
                rust_fontconfig::FontBytes::Mmapped(_) => Self::Ends,
            }
        }
    }

    /// The number that tells one font from another. The painter and the stores of finished letters
    /// ask for a font by it alone.
    fn identity(font_bytes: &[u8], font_index: usize, counts: Counts) -> u64 {
        use std::{
            collections::hash_map::DefaultHasher,
            hash::{Hash, Hasher},
        };

        const END: usize = 4096;
        let mut hasher = DefaultHasher::new();
        counts.hash(&mut hasher);
        font_bytes.len().hash(&mut hasher);
        match counts {
            Counts::Whole => font_bytes.hash(&mut hasher),
            Counts::Ends => {
                font_bytes[..font_bytes.len().min(END)].hash(&mut hasher);
                font_bytes[font_bytes.len().saturating_sub(END)..].hash(&mut hasher);
            }
        }
        font_index.hash(&mut hasher);
        hasher.finish()
    }

    impl ParsedFont {
        /// Parse a font from bytes using allsorts
        ///
        /// # Arguments
        /// * `font_bytes` - The font file data
        /// * `font_index` - Index of the font in a font collection (0 for single fonts)
        /// * `warnings` - Optional vector to collect parsing warnings
        ///
        /// # Returns
        /// `Some(ParsedFont)` if parsing succeeds, `None` otherwise
        ///
        /// Note: Outlines are decoded lazily by `get_or_decode_glyph`;
        /// `LocaGlyf::load` runs eagerly here. Use `from_bytes_shared`
        /// for the lazy-LocaGlyf production path.
        pub fn from_bytes(
            font_bytes: &[u8],
            font_index: usize,
            warnings: &mut Vec<FontParseWarning>,
        ) -> Option<Self> {
            // `from_bytes` keeps the eager-LocaGlyf behaviour for the
            // small number of callers (mainly tests) that don't have
            // an `Arc<[u8]>` to keep alive for the lazy path.
            let mut font = Self::from_bytes_internal(font_bytes, font_index, warnings, false)?;
            font.hash = identity(font_bytes, font_index, Counts::Whole);
            // Retain an owned copy of the source bytes so the face can later be
            // subset/embedded (PDF export, save->parse roundtrips). Callers pass a
            // borrowed slice that may not outlive us, so we own it here. Mirrors
            // `from_bytes_shared`, which retains the caller's `Arc<FontBytes>`.
            if font.original_bytes.is_none() {
                font.original_bytes = Some(Arc::new(rust_fontconfig::FontBytes::Owned(Arc::from(
                    font_bytes.to_vec(),
                ))));
            }
            font.measure_space();
            Some(font)
        }

        /// Shared implementation of `from_bytes` / `from_bytes_shared`.
        ///
        /// `defer_loca_glyf = true` skips the `LocaGlyf::load` call
        /// here so the caller (`from_bytes_shared`) can install a
        /// `LocaGlyfState::Deferred` slot that re-parses on first
        /// glyph decode. Saves the load-then-drop cycle the previous
        /// arrangement paid (`from_bytes_shared` used to call
        /// `from_bytes` and immediately replace the loaded `LocaGlyf`
        /// with a Deferred slot, throwing away ~hundreds of KiB of
        /// loca+glyf bytes per face for fonts in the chain that get
        /// loaded but never rasterized).
        fn from_bytes_internal(
            font_bytes: &[u8],
            font_index: usize,
            warnings: &mut Vec<FontParseWarning>,
            defer_loca_glyf: bool,
        ) -> Option<Self> {
            use allsorts::{binary::read::ReadScope, font_data::FontData};
            fn provider_err(font_index: usize, e: impl fmt::Display) -> FontParseWarning {
                FontParseWarning::error(format!(
                    "Failed to get table provider for font index {font_index}: {e}"
                ))
            }

            let scope = ReadScope::new(font_bytes);
            let font_file = match scope.read::<FontData<'_>>() {
                Ok(ff) => ff,
                Err(e) => {
                    warnings.push(FontParseWarning::error(format!(
                        "Failed to read font data: {e}"
                    )));
                    return None;
                }
            };
            // FIX (2026-06-02): route OpenType fonts through the CONCRETE provider
            // (`OffsetTableFontProvider`) instead of `FontData::table_provider`'s
            // `Box<dyn FontTableProvider>`. On the lifted/web backend the trait-object
            // VTABLE dispatch (allsorts font_data.rs:45 `self.provider.table_data(tag)`)
            // mis-lifts: the vtable's fn-pointers are untranslated native addresses, so the
            // indirect-call dispatcher routes the dyn call to the WRONG `table_data` impl,
            // which returns a `Cow::Owned` garbage buffer → `HeadTable::read` errors → font
            // parse returns None → text measures height 0. A concrete provider makes every
            // `table_data` a DIRECT (monomorphized) call, which lifts correctly. Woff/Woff2
            // keep the dyn path (they're not used on the web backend's embedded TTF).
            match font_file {
                FontData::OpenType(otf) => {
                    // Prefer the hand-rolled provider (reads font_bytes directly) over
                    // allsorts' OffsetTableFontProvider, whose lifted table reads are garbage
                    // on the web backend. Fall back to allsorts only if the manual layout
                    // parse can't recognise the sfnt (e.g. an unusual TTC).
                    if let Some(mp) = ManualTableProvider::new(font_bytes, font_index) {
                        Self::from_provider(mp, font_bytes, font_index, warnings, defer_loca_glyf)
                    } else {
                        match otf.table_provider(font_index) {
                            Ok(p) => Self::from_provider(
                                p,
                                font_bytes,
                                font_index,
                                warnings,
                                defer_loca_glyf,
                            ),
                            Err(e) => {
                                warnings.push(provider_err(font_index, e));
                                None
                            }
                        }
                    }
                }
                other => match other.table_provider(font_index) {
                    Ok(p) => {
                        Self::from_provider(p, font_bytes, font_index, warnings, defer_loca_glyf)
                    }
                    Err(e) => {
                        warnings.push(provider_err(font_index, e));
                        None
                    }
                },
            }
        }

        /// Build a `ParsedFont` from a concrete [`FontTableProvider`]. Split out of
        /// `from_bytes_internal` (2026-06-02) so OpenType fonts use the concrete
        /// `OffsetTableFontProvider` (direct `table_data` calls that lift correctly on
        /// the web backend) rather than `FontData::table_provider`'s `Box<dyn>`, whose
        /// trait-object vtable dispatch mis-lifts (wrong impl → Owned garbage → parse fail).
        #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
        #[allow(clippy::too_many_lines)] // large but cohesive: single-purpose layout/render/parse
                                         // routine (one branch per case)
        fn from_provider<P: FontTableProvider>(
            provider: P,
            font_bytes: &[u8],
            font_index: usize,
            warnings: &mut Vec<FontParseWarning>,
            defer_loca_glyf: bool,
        ) -> Option<Self> {
            use allsorts::{
                binary::read::ReadScope,
                tables::{
                    cmap::{owned::CmapSubtable as OwnedCmapSubtable, CmapSubtable},
                    FontTableProvider, HeadTable, HheaTable, MaxpTable,
                },
                tag,
            };

            // Extract font name from NAME table early (before provider is moved).
            // WEB-LIFT FIX (2026-06-02): NameTable::string_for_id decodes the NAME strings via
            // `encoding_rs` (Mac Roman / UTF-16 charset state machines), whose jump-tables
            // are NOT devirt'd by the remill lift → MISSING_BLOCK trap (proven: trap in
            // encoding_rs::Decoder::decode_to_utf8). font_name is OPTIONAL metadata (NOT used
            // for layout/metrics/shaping — those are binary head/hhea/maxp/cmap/glyf), so skip
            // the NAME-string decode on the web backend to avoid encoding_rs entirely.
            // The FAMILY name (ID 16, else ID 1) decides the browsers' macOS
            // ascent boost (`browser_ascent_boost`); without a name table
            // (and on the web backend) a face gets none.
            #[cfg(feature = "web_lift")]
            let (font_name, family_name): (Option<String>, Option<String>) = (None, None);
            #[cfg(not(feature = "web_lift"))]
            let (font_name, family_name) = provider
                .table_data(tag::NAME)
                .ok()
                .flatten()
                .and_then(|name_data| {
                    let name_table = ReadScope::new(&name_data)
                        .read::<allsorts::tables::NameTable<'_>>()
                        .ok()?;
                    Some((
                        name_table.string_for_id(allsorts::tables::NameTable::POSTSCRIPT_NAME),
                        name_table
                            .string_for_id(allsorts::tables::NameTable::TYPOGRAPHIC_FAMILY_NAME)
                            .or_else(|| {
                                name_table
                                    .string_for_id(allsorts::tables::NameTable::FONT_FAMILY_NAME)
                            }),
                    ))
                })
                .unwrap_or((None, None));

            // DIAG (2026-06-02, REVERT): pinpoint the web font-parse-fails root — does HEAD
            // fail because table_data can't find/return the table (directory mis-lift) or
            // because HeadTable::read errors (table-read mis-lift)? Surfaced via warnings.
            let head_table = match provider.table_data(tag::HEAD) {
                Ok(Some(head_cow)) => {
                    // DIAG: is the HEAD table data CORRECT (magicNumber 0x5F0F3CF5 @ off 12 →
                    // HeadTable::read mis-lifts) or WRONG bytes (directory offset mis-lift)?
                    let bb = head_cow.as_ref();
                    let magic = if bb.len() >= 16 {
                        (u32::from(bb[12]) << 24)
                            | (u32::from(bb[13]) << 16)
                            | (u32::from(bb[14]) << 8)
                            | u32::from(bb[15])
                    } else {
                        0
                    };
                    if let Ok(h) = ReadScope::new(&head_cow).read::<HeadTable>() {
                        h
                    } else {
                        // DIAG: surface the sliced offset (how wrong) as hex — "HO" + 8 hex
                        // of (head_cow.ptr - font_bytes.ptr). garbage→offset-read mis-lift;
                        // 00000000→base; plausible-but-wrong→record mapping. "RF"=bytes-OK.
                        let m = if magic == 0x5F0F_3CF5 {
                            "RF000000".to_string()
                        } else {
                            let off = (head_cow.as_ref().as_ptr() as usize)
                                .wrapping_sub(font_bytes.as_ptr() as usize);
                            let mut msg = String::new();
                            // B=Borrowed(slice of font_bytes, ptr-arith/base mis-lift) vs
                            // O=Owned(decompressed/copied Vec — wrong path for plain TTF).
                            msg.push(if matches!(head_cow, std::borrow::Cow::Borrowed(_)) {
                                'B'
                            } else {
                                'O'
                            });
                            msg.push_str("HO");
                            let mut sh: i32 = 28;
                            while sh >= 0 {
                                let d = ((off >> sh) & 0xf) as u8;
                                msg.push((if d < 10 { b'0' + d } else { b'a' + d - 10 }) as char);
                                sh -= 4;
                            }
                            msg
                        };
                        warnings.push(FontParseWarning::error(m));
                        return None;
                    }
                }
                Ok(None) => {
                    // DIAG (REVERT): bytes+len+read_item-count+dir all proved OK (N0fr0fc0fg1)
                    // yet find_table_record(HEAD)=None though 'head' is rec[7] on disk. So
                    // either read_item's table_tag FIELD is garbage, or tag::HEAD mis-lifts, or
                    // the u32 == mis-lifts. t7 = tags[7] (should be 0x68656164 'head' low16
                    // =6164); H = tag::HEAD low16 (should be 6164); f = ANY tag==HEAD via an
                    // indexed compare loop (NOT .iter().any). "T<4h t7>H<4h HEAD>f<0|1>".
                    //   T6164 H6164 f1 → values+compare OK (won't reach here — HEAD found)
                    //   T6164 H6164 f0 → the u32 == comparison mis-lifts
                    //   T!=6164        → read_item table_tag FIELD garbage (tuple read mis-lift)
                    //   H!=6164        → tag::HEAD const mis-lifts
                    #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/
                                                               // fixed-point/debug-marker cast
                    fn hx(m: &mut String, val: u32, nibbles: i32) {
                        let mut sh = (nibbles - 1) * 4;
                        while sh >= 0 {
                            let d = ((val >> sh) & 0xf) as u8;
                            m.push((if d < 10 { b'0' + d } else { b'a' + d - 10 }) as char);
                            sh -= 4;
                        }
                    }
                    // DECISIVE: tags[8] (head, file off 124) reads 0 but tags[2] (off 28) is OK.
                    // Read the SAME offsets from from_provider's LOCAL font_bytes param (proven
                    // correct at off 4/12). If local@124 = 0x6865 'he' but provider tags[8]=0 ⇒
                    // STORED-SLICE issue (provider self.data fat-ptr mis-lifts) → read locally.
                    // If local@124 = 0 ⇒ the font CONST is only PARTIALLY MIRRORED into the wasm
                    // (deep data-mirror gap) → table data is simply absent. local@93596 (=0x16f9c,
                    // head TABLE data start) further maps the mirror: 'he'/nonzero vs 0.
                    let loc124 = if font_bytes.len() >= 126 {
                        (u32::from(font_bytes[124]) << 8) | u32::from(font_bytes[125])
                    } else {
                        0xEEEE
                    };
                    let loc_head = if font_bytes.len() >= 93598 {
                        (u32::from(font_bytes[93596]) << 8) | u32::from(font_bytes[93597])
                    } else {
                        0xEEEE
                    };
                    let mut m = String::from("L"); // local font_bytes[124..126] (head dir record):
                    hx(&mut m, loc124 & 0xffff, 4); // 6865 'he' = mirrored; 0000 = not
                    m.push('H'); // local font_bytes[93596..] (head TABLE data, deep):
                    hx(&mut m, loc_head & 0xffff, 4);
                    warnings.push(FontParseWarning::error(m));
                    return None;
                }
                Err(_) => {
                    warnings.push(FontParseWarning::error("HEAD_DATAERR".to_string()));
                    return None;
                }
            };

            let maxp_table = provider
                .table_data(tag::MAXP)
                .ok()
                .and_then(|maxp_data| ReadScope::new(&maxp_data?).read::<MaxpTable>().ok())
                .unwrap_or(MaxpTable {
                    num_glyphs: 0,
                    version1_sub_table: None,
                });

            let num_glyphs = maxp_table.num_glyphs as usize;

            // Compute byte offset+length into font_bytes for hmtx/vmtx
            // instead of copying the table data. The provider returns a
            // borrowed slice for OpenType fonts, so we can derive the
            // offset via pointer arithmetic.
            let hmtx_range = provider
                .table_data(tag::HMTX)
                .ok()
                .and_then(|cow_opt| {
                    let cow = cow_opt?;
                    match cow {
                        std::borrow::Cow::Borrowed(slice) => {
                            let base = font_bytes.as_ptr() as usize;
                            let ptr = slice.as_ptr() as usize;
                            let offset = ptr.checked_sub(base)?;
                            if offset + slice.len() <= font_bytes.len() {
                                Some((offset, slice.len()))
                            } else {
                                None
                            }
                        }
                        std::borrow::Cow::Owned(_) => None,
                    }
                })
                .unwrap_or((0, 0));

            let vmtx_range = provider
                .table_data(tag::VMTX)
                .ok()
                .and_then(|s| {
                    let slice = s?;
                    let base = font_bytes.as_ptr() as usize;
                    let ptr = slice.as_ptr() as usize;
                    let offset = ptr.checked_sub(base)?;
                    if offset + slice.len() <= font_bytes.len() {
                        Some((offset, slice.len()))
                    } else {
                        None
                    }
                })
                .unwrap_or((0, 0));

            // Parse vhea table (same format as hhea, used for vertical metrics)
            let vhea_table = provider
                .table_data(tag::VHEA)
                .ok()
                .and_then(|vhea_data| ReadScope::new(&vhea_data?).read::<HheaTable>().ok());

            // hhea is required per the OpenType spec; return None if missing
            let hhea_table = provider
                .table_data(tag::HHEA)
                .ok()
                .and_then(|hhea_data| ReadScope::new(&hhea_data?).read::<HheaTable>().ok())?;

            // The OS/2 x-height and cap height (`sxHeight` / `sCapHeight`,
            // version 2 and later; 0 means "not given"): the strut's
            // `vertical-align: middle` and `text-box-edge: ex / cap` read
            // them, with 0.5em / 0.7em only for a face without them.
            let (x_height, cap_height) = provider
                .table_data(tag::OS_2)
                .ok()
                .flatten()
                .and_then(|os2_data| {
                    ReadScope::new(&os2_data)
                        .read_dep::<allsorts::tables::os2::Os2>(os2_data.len())
                        .ok()
                })
                .and_then(|os2| os2.version2to4)
                .map_or((None, None), |v| {
                    (
                        (v.s_x_height > 0).then(|| f32::from(v.s_x_height)),
                        (v.s_cap_height > 0).then(|| f32::from(v.s_cap_height)),
                    )
                });

            // Build layout-specific font metrics
            let font_metrics = LayoutFontMetrics {
                units_per_em: if head_table.units_per_em == 0 {
                    1000
                } else {
                    head_table.units_per_em
                },
                ascent: f32::from(hhea_table.ascender),
                descent: f32::from(hhea_table.descender),
                line_gap: f32::from(hhea_table.line_gap),
                x_height,
                cap_height,
                browser_ascent_boost: browser_ascent_boost(family_name.as_deref()),
            };

            // Build PDF-specific font metrics
            let pdf_font_metrics =
                Self::parse_pdf_font_metrics(font_bytes, font_index, &head_table, &hhea_table);

            // Use allsorts LocaGlyf for on-demand outline extraction. We
            // *load* LocaGlyf eagerly (it owns ~tens of KiB of loca +
            // ~hundreds of KiB of glyf bytes) but we *don't* decode any
            // glyph outlines up front — that's the big RSS win. Glyphs
            // are decoded by `ParsedFont::get_or_decode_glyph` on first
            // access from the CPU/GPU rasterizer.
            //
            // When `defer_loca_glyf` is set (production lazy path via
            // `from_bytes_shared`), we skip `LocaGlyf::load` here too —
            // the caller will overwrite the slot with
            // `LocaGlyfState::Deferred` carrying the source bytes
            // `Arc<[u8]>`, and the load happens on the first
            // `get_or_decode_glyph` call. This avoids parsing
            // ~hundreds of KiB per face for fonts that get resolved
            // into a chain but never actually rasterized (typical
            // for fallback fonts in CSS chains).
            let has_glyf = provider.has_table(tag::GLYF) && provider.has_table(tag::LOCA);
            // Cache `has_gvar` before `provider` gets moved into
            // `allsorts::font::Font::new(provider)` further down —
            // it's the cheapest way to detect a variable font and
            // avoids the borrow-after-move that a later
            // `provider.has_table(tag::GVAR)` would incur.
            let has_gvar = provider.has_table(tag::GVAR);
            // The AAT tracking table (Apple's system faces), read before
            // `provider` moves too.
            let tracking = provider
                .table_data(tag::TRAK)
                .ok()
                .flatten()
                .and_then(|data| Tracking::parse(&data))
                .map(Arc::new);
            let loca_glyf_opt: Option<Arc<std::sync::Mutex<LocaGlyf>>> =
                if has_glyf && !defer_loca_glyf {
                    match LocaGlyf::load(&provider) {
                        Ok(lg) => Some(Arc::new(std::sync::Mutex::new(lg))),
                        Err(e) => {
                            warnings.push(FontParseWarning::warning(format!(
                                "Failed to load LocaGlyf: {e} — falling back to hmtx-only"
                            )));
                            None
                        }
                    }
                } else {
                    None
                };

            // Lazy `glyph_cache` starts empty; the space-glyph stub
            // below pre-inserts gid 0 / space so the shaper's
            // cmap-miss fallback has something to render without
            // racing with a decode.

            let mut font_data_impl = allsorts::font::Font::new(provider).ok()?;

            // The TrueType hinting instance is built on first use, from the
            // source bytes the constructors attach (`ParsedFont::hint_instance`).

            // Stash raw GSUB/GPOS bytes for lazy parse. Typical fonts
            // have ~tens of KiB of GSUB + a few-to-tens of KiB of GPOS —
            // dwarfed by glyph outlines — so we keep the bytes around
            // and only spend `LayoutTable::read` + `new_layout_cache`
            // cycles when the shaper actually needs them (via
            // `ParsedFont::gsub` / `::gpos`). For an ASCII run where no
            // substitution / kerning is required, we skip both entirely.
            let gsub_bytes = font_data_impl
                .font_table_provider
                .table_data(tag::GSUB)
                .ok()
                .flatten()
                .map(|table| TableBytes::of(table, font_bytes));
            let gpos_bytes = font_data_impl
                .font_table_provider
                .table_data(tag::GPOS)
                .ok()
                .flatten()
                .map(|table| TableBytes::of(table, font_bytes));
            let opt_gdef_table = font_data_impl.gdef_table().ok().and_then(|o| o);
            let num_glyphs = font_data_impl.num_glyphs();

            let opt_kern_table = font_data_impl.kern_table().ok().and_then(|s| s);

            let cmap_data = font_data_impl.cmap_subtable_data();
            let cmap_subtable = ReadScope::new(cmap_data);
            let cmap_subtable = cmap_subtable
                .read::<CmapSubtable<'_>>()
                .ok()
                .and_then(|s| s.to_owned());

            // The callers that hold the whole font in memory put the number of all its bytes here.
            let hash = identity(font_bytes, font_index, Counts::Ends);

            let font = Self {
                hash,
                font_metrics,
                pdf_font_metrics,
                num_glyphs,
                hhea_table,
                hmtx_range,
                vmtx_range,
                vhea_table,
                maxp_table,
                gsub_bytes,
                gsub_cache_lazy: std::sync::OnceLock::new(),
                gpos_bytes,
                gpos_cache_lazy: std::sync::OnceLock::new(),
                opt_gdef_table,
                opt_kern_table,
                cmap_subtable,
                last_used: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                is_variable_font: has_gvar,
                tracking,
                glyph_cache: Arc::new(rust_fontconfig::StLock::new(BTreeMap::new())),
                glyph_room: Arc::new(Room::of_font(font_bytes.len())),
                // Eager path: `from_bytes` loaded LocaGlyf immediately
                // (or set None if the font has no loca+glyf). Lazy
                // callers use `from_bytes_shared` which replaces this
                // with `LocaGlyfState::Deferred` before returning.
                loca_glyf: LocaGlyfState::Loaded(loca_glyf_opt),
                space_width: None,
                mock: None,
                reverse_glyph_cache: BTreeMap::new(),
                // Don't retain the source bytes by default — layout and
                // raster don't need them. PDF subsetting / `to_bytes`
                // callers opt in via `with_source_bytes`.
                original_bytes: None,
                original_index: font_index,
                index_to_cid: BTreeMap::new(), // Will be filled for CFF fonts
                font_type: FontType::TrueType, // Default, will be updated if CFF
                font_name,
                hint_slot: std::sync::OnceLock::new(),
            };

            // The space's advance is measured by the constructors once the source
            // bytes are attached (`measure_space`): `hmtx` is read from them, so
            // here every advance still reads back 0.
            Some(font)
        }

        /// Measures the space (`space_width`, [`ParsedFont::get_space_width`]) and
        /// pre-decodes its glyph into the lazy `glyph_cache`, from the `hmtx` of the
        /// attached source bytes. Every constructor calls it once the bytes are
        /// attached (and [`ParsedFont::with_source_bytes`] again): measured before,
        /// in `from_bytes_internal`, every advance read back 0 and every font's
        /// space was 0 wide.
        ///
        /// Space typically has no outline, so the decoder's outline visitor returns
        /// nothing useful and we'd spin re-decoding it every shape — short-circuit
        /// with a hand-rolled record carrying the hmtx advance.
        fn measure_space(&mut self) {
            let space_width = self.get_space_width_internal();
            self.space_width = space_width;
            let Some(space_gid) = self.lookup_glyph_index(' ' as u32) else {
                return;
            };
            // A space of 0 advance (or none) decodes lazily, as any glyph.
            let Some(space_width_val) = space_width.filter(|w| *w > 0) else {
                return;
            };
            let space_record = OwnedGlyph {
                bounding_box: OwnedGlyphBoundingBox {
                    max_x: 0,
                    max_y: 0,
                    min_x: 0,
                    min_y: 0,
                },
                horz_advance: u16::try_from(space_width_val).unwrap_or(u16::MAX),
                outline: Vec::new(),
                phantom_points: None,
                raw_points: None,
                raw_on_curve: None,
                raw_contour_ends: None,
                instructions: None,
            };
            // StLock::write() is infallible (Result<_, Infallible>). Replaces a record
            // decoded from the bytes attached before (`with_source_bytes`).
            let Ok(mut cache) = self.glyph_cache.write();
            cache.insert(space_gid, Arc::new(space_record));
        }

        /// Attach the source font bytes to this `ParsedFont`, enabling
        /// [`ParsedFont::to_bytes`] and [`ParsedFont::subset`] (both of
        /// which the layout / shaping path never calls).
        ///
        /// Takes an `Arc<FontBytes>` so the same file's bytes can be
        /// shared across every face of a `.ttc` at zero extra cost —
        /// pair with [`rust_fontconfig::FcFontCache::get_font_bytes`].
        /// For ad-hoc PDF callers that have raw heap bytes, wrap them
        /// via `Arc::new(FontBytes::Owned(Arc::from(vec)))`.
        #[must_use]
        pub fn with_source_bytes(mut self, bytes: Arc<rust_fontconfig::FontBytes>) -> Self {
            self.original_bytes = Some(bytes);
            self.measure_space();
            self
        }

        /// Lazy-friendly constructor — identical to
        /// [`ParsedFont::from_bytes`] except that `LocaGlyf` is
        /// **not** loaded during the call. Instead, the supplied
        /// `Arc<[u8]>` is retained and `LocaGlyf::load` runs the first
        /// time [`get_or_decode_glyph`] needs glyph outlines for this
        /// face.
        ///
        /// Fonts that get resolved into a CSS fallback chain but are
        /// never actually rasterized (common on desktop — e.g. every
        /// face of HelveticaNeue.ttc loads, but only one or two are
        /// shaped) then pay zero loca/glyf cost.
        ///
        /// Production callers (the reftest harness, `LayoutWindow`,
        /// `cpurender`) should prefer this constructor. Tests that
        /// inspect `glyph_records_decoded` directly and don't want
        /// a lazy path keep using `from_bytes`.
        pub fn from_bytes_shared(
            bytes: Arc<rust_fontconfig::FontBytes>,
            font_index: usize,
            warnings: &mut Vec<FontParseWarning>,
        ) -> Option<Self> {
            // Skip the eager LocaGlyf::load via `defer_loca_glyf=true`
            // — saves the load-then-drop cycle the prior arrangement
            // paid (when this called `from_bytes`, allocated
            // ~hundreds of KiB of loca+glyf bytes, then immediately
            // replaced the slot with `Deferred` and dropped them).
            // `bytes.as_ref()` derefs FontBytes → &[u8] (mmap or owned
            // — same code path).
            let mut font = Self::from_bytes_internal(bytes.as_ref(), font_index, warnings, true)?;
            font.hash = identity(bytes.as_ref(), font_index, Counts::of(&bytes));
            font.original_bytes = Some(bytes.clone());
            font.loca_glyf = LocaGlyfState::Deferred {
                bytes,
                font_index,
                loaded: Arc::new(std::sync::Mutex::new(None)),
            };
            font.measure_space();
            Some(font)
        }

        /// Resolve the current face's `LocaGlyf`, loading it lazily
        /// on first call when `loca_glyf` is `Deferred`. Returns
        /// `None` when the font has no usable loca+glyf (CFF fonts
        /// or parse failures).
        fn resolve_loca_glyf(&self) -> Option<Arc<std::sync::Mutex<LocaGlyf>>> {
            use allsorts::{
                binary::read::ReadScope, font_data::FontData, tables::FontTableProvider,
            };
            match &self.loca_glyf {
                LocaGlyfState::Loaded(inner) => inner.clone(),
                LocaGlyfState::Deferred {
                    bytes,
                    font_index,
                    loaded,
                } => {
                    // Fast path: cached LocaGlyf is present.
                    if let Ok(guard) = loaded.lock() {
                        if let Some(arc) = guard.as_ref() {
                            return Some(Arc::clone(arc));
                        }
                    }
                    let _p = crate::probe::Probe::span("resolve_loca_glyf");

                    // Slow path: parse provider + load LocaGlyf without
                    // holding the slot's lock (allsorts can take a
                    // millisecond or two on a fresh load). Re-check
                    // after acquiring the write lock so a parallel
                    // decoder doesn't double-load.
                    let scope = ReadScope::new(bytes.as_slice());
                    let font_data = scope.read::<FontData<'_>>().ok()?;
                    let provider = font_data.table_provider(*font_index).ok()?;
                    // Gate on table presence to match the `from_bytes`
                    // has_glyf check; avoids a spurious warning on
                    // CFF fonts that sneak into the Deferred path.
                    if !provider.has_table(tag::GLYF) || !provider.has_table(tag::LOCA) {
                        return None;
                    }
                    // Zero-copy: keep `glyf` as a view into the already-resident
                    // (mmap'd) font bytes instead of copying the whole table
                    // (~20 MB for a large font) onto the heap. `bytes` is the
                    // exact buffer `provider` reads from, so load_shared can
                    // anchor the glyf range inside it (falling back to an owned
                    // copy if it ever can't). Audit §3.3a.
                    let owner: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
                    let new_arc = LocaGlyf::load_shared(&provider, owner)
                        .ok()
                        .map(|lg| Arc::new(std::sync::Mutex::new(lg)))?;

                    if let Ok(mut guard) = loaded.lock() {
                        if let Some(existing) = guard.as_ref() {
                            return Some(Arc::clone(existing));
                        }
                        *guard = Some(Arc::clone(&new_arc));
                    }
                    Some(new_arc)
                }
            }
        }

        /// Source bytes for PDF subsetting / table extraction.
        ///
        /// Looks in two places:
        /// - `original_bytes` (set by [`ParsedFont::with_source_bytes`] for legacy PDF-first
        ///   construction).
        /// - `LocaGlyfState::Deferred.bytes` (set by [`ParsedFont::from_bytes_shared`] — the
        ///   production lazy path, which already retains an `Arc<[u8]>` for the lazy loca/glyf
        ///   loader).
        ///
        /// Returns `None` only for `ParsedFont`s built via the eager
        /// `from_bytes` path without an explicit `with_source_bytes`
        /// call — i.e. unit tests that load a font and don't touch
        /// PDF.
        pub fn source_bytes_for_subset(&self) -> Option<Arc<rust_fontconfig::FontBytes>> {
            if let Some(bytes) = &self.original_bytes {
                return Some(Arc::clone(bytes));
            }
            if let LocaGlyfState::Deferred { bytes, .. } = &self.loca_glyf {
                return Some(Arc::clone(bytes));
            }
            None
        }

        /// Read the monotonic-clock nanos timestamp of the most
        /// recent [`get_or_decode_glyph`] call on this face, or `0`
        /// if it's never been touched.
        pub fn last_used_nanos(&self) -> u64 {
            self.last_used.load(std::sync::atomic::Ordering::Relaxed)
        }

        /// Stamps this face as used now, as [`Self::get_or_decode_glyph`]
        /// does: for a renderer that draws a run from cached glyph paths
        /// without decoding any of its glyphs, once per run.
        pub fn touch(&self) {
            self.last_used
                .store(monotonic_now_nanos(), std::sync::atomic::Ordering::Relaxed);
        }

        /// Drop the cached `LocaGlyf` for this face if it's
        /// `Deferred`-with-bytes-retained — so the next
        /// [`get_or_decode_glyph`] re-parses from `bytes`. No-op for
        /// `Loaded` faces (no source bytes to fall back to).
        ///
        /// Used by [`crate::text3::cache::FontManager::evict_unused`]
        /// and exposed publicly so embedders can free memory under
        /// pressure on fonts they no longer need to render.
        pub fn evict_loca_glyf(&self) -> bool {
            match &self.loca_glyf {
                LocaGlyfState::Deferred { loaded, .. } => {
                    if let Ok(mut guard) = loaded.lock() {
                        if guard.is_some() {
                            *guard = None;
                            return true;
                        }
                    }
                    false
                }
                LocaGlyfState::Loaded(_) => false,
            }
        }

        /// Fetch the parsed GSUB cache if this font has one, parsing
        /// it from the retained `gsub_bytes` on first access.
        ///
        /// Moved out of the eager `from_bytes` path because most text
        /// runs never trigger GSUB — plain ASCII without ligatures is
        /// handled entirely by the cmap + hmtx fast path. Building
        /// `LayoutCacheData<GSUB>` up front reserved ~0.5–2 MiB per
        /// face just to throw it away on pages that don't shape
        /// complex scripts.
        pub fn gsub(&self) -> Option<&GsubCache> {
            self.gsub_cache_lazy
                .get_or_init(|| {
                    use allsorts::{
                        binary::read::ReadScope,
                        layout::{new_layout_cache, LayoutTable, GSUB},
                    };
                    let bytes = self.table_bytes(self.gsub_bytes.as_ref()?)?;
                    ReadScope::new(bytes)
                        .read::<LayoutTable<GSUB>>()
                        .ok()
                        .map(new_layout_cache)
                })
                .as_ref()
        }

        /// Whether the GSUB table offers the feature `feature_tag` in the
        /// default language system of `script_tag` (the `DFLT` script when
        /// the face has no table for that script).
        #[must_use]
        pub fn has_gsub_feature_tag(&self, script_tag: u32, feature_tag: u32) -> bool {
            let Some(gsub) = self.gsub() else {
                return false;
            };
            let table = &gsub.layout_table;
            let Ok(Some(script)) = table.find_script_or_default(script_tag) else {
                return false;
            };
            let Ok(Some(langsys)) = script.find_langsys_or_default(None) else {
                return false;
            };
            matches!(table.find_langsys_feature(langsys, feature_tag, None), Ok(Some(_)))
        }

        /// Fetch the parsed GPOS cache if this font has one, parsing
        /// it from the retained `gpos_bytes` on first access. See
        /// [`ParsedFont::gsub`] for the motivation.
        pub fn gpos(&self) -> Option<&GposCache> {
            self.gpos_cache_lazy
                .get_or_init(|| {
                    use allsorts::{
                        binary::read::ReadScope,
                        layout::{new_layout_cache, LayoutTable, GPOS},
                    };
                    let bytes = self.table_bytes(self.gpos_bytes.as_ref()?)?;
                    ReadScope::new(bytes)
                        .read::<LayoutTable<GPOS>>()
                        .ok()
                        .map(new_layout_cache)
                })
                .as_ref()
        }

        /// Fetch an `OwnedGlyph` for `gid`, decoding it on first access.
        ///
        /// Cached in the `Arc<RwLock<…>>` `glyph_cache` so subsequent
        /// calls (including across clones of this `ParsedFont`) hit the
        /// cache. Returns `None` when `gid >= num_glyphs` or the font
        /// has no loca+glyf and no hmtx entry for the glyph. For CFF
        /// fonts the returned record has an empty outline and an advance
        /// pulled from hmtx — matching the pre-lazy behaviour.
        ///
        /// Called on the rasterizer hot path; performance budget is a
        /// few µs per unique glyph (first hit) and an Arc bump + `BTreeMap`
        /// lookup (cache hits). The write lock is held only across the
        /// decode, not across the caller's use of the returned Arc.
        pub fn get_or_decode_glyph(&self, gid: u16) -> Option<Arc<OwnedGlyph>> {
            use std::sync::Arc;
            if usize::from(gid) >= self.num_glyphs as usize {
                return None;
            }
            // Bump the LRU timestamp so `FontManager::evict_unused`
            // can tell this face is still in use. Cheap atomic store
            // (Relaxed — eviction reads the same atomic and tolerates
            // a slightly stale value, which only causes "evict, then
            // re-load on next access" — never an incorrect render).
            self.last_used
                .store(monotonic_now_nanos(), std::sync::atomic::Ordering::Relaxed);

            // Fast path: cache hit.
            {
                // StLock::read() is infallible; tight block drops the read
                // guard before the write lock below (deadlock avoidance).
                let Ok(cache) = self.glyph_cache.read();
                if let Some(existing) = cache.get(&gid) {
                    return Some(Arc::clone(existing));
                }
            }

            // Miss: decode. We drop the read lock before taking the
            // write lock to avoid deadlock, and we re-check on the way
            // in because another thread may have decoded the same glyph
            // in between.
            let record = self.decode_glyph_inner(gid);
            let arc = Arc::new(record);
            {
                // StLock::write() is infallible (Result<_, Infallible>).
                let Ok(mut cache) = self.glyph_cache.write();
                cache.entry(gid).or_insert_with(|| Arc::clone(&arc));
                // If another thread beat us to the insert, return theirs
                // so all callers observe the same Arc.
                if let Some(winner) = cache.get(&gid) {
                    return Some(Arc::clone(winner));
                }
            }
            Some(arc)
        }

        /// Eagerly decode every glyph into the lazy `glyph_cache`,
        /// restoring the pre-lazy "every glyph is materialised at
        /// construction time" behaviour. Used by tests that iterate
        /// or compare against reference tooling, and by embedders
        /// that want a walkable view without driving every shape
        /// through `get_or_decode_glyph`.
        ///
        /// After `prime_glyph_cache`, callers can use
        /// [`ParsedFont::for_each_decoded_glyph`] or
        /// [`ParsedFont::glyph_cache_snapshot`] to observe the
        /// populated cache.
        #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/
                                                   // debug-marker cast
        pub fn prime_glyph_cache(&mut self) {
            let n = self.num_glyphs as usize;
            for glyph_index in 0..n {
                let gid = glyph_index as u16;
                drop(self.get_or_decode_glyph(gid));
            }
        }

        /// Walk every entry currently in the lazy `glyph_cache`,
        /// invoking `f(gid, &OwnedGlyph)` for each. Holds a read
        /// lock for the duration; do not call back into the font
        /// from `f`. The cache is populated on demand by
        /// [`ParsedFont::get_or_decode_glyph`] (and bulk-prefilled
        /// by [`ParsedFont::prime_glyph_cache`]).
        pub fn for_each_decoded_glyph<F: FnMut(u16, &OwnedGlyph)>(&self, mut f: F) {
            {
                // StLock::read() is infallible (Result<_, Infallible>).
                let Ok(cache) = self.glyph_cache.read();
                for (gid, glyph) in cache.iter() {
                    f(*gid, glyph.as_ref());
                }
            }
        }

        /// Snapshot of the currently-decoded glyphs as a
        /// `BTreeMap<u16, Arc<OwnedGlyph>>`. Cheap (clones the
        /// Arcs, not the records). Used by callers that want to
        /// hand the map off across an API boundary; for in-place
        /// iteration prefer [`ParsedFont::for_each_decoded_glyph`].
        pub fn glyph_cache_snapshot(&self) -> BTreeMap<u16, Arc<OwnedGlyph>> {
            self.glyph_cache
                .read()
                .map_or_default(|c| c.clone())
        }

        /// Core decode routine: produces one `OwnedGlyph` for `gid` by
        /// locking `loca_glyf` and running allsorts' outline visitor +
        /// raw-simple-glyph extraction. Factored out so both
        /// [`get_or_decode_glyph`] and [`prime_glyph_cache`] share it.
        ///
        /// Always returns an `OwnedGlyph` — if anything in the decode
        /// chain fails, falls back to an empty-outline record with the
        /// `hmtx` advance. This mirrors the pre-lazy behaviour where
        /// every gid ended up in `glyph_records_decoded`.
        /// The bytes of a table kept as `table` ([`TableBytes`]): its range of
        /// the source bytes, or its copy. `None` for a range when the source
        /// bytes are not attached or do not reach that far.
        fn table_bytes<'a>(&'a self, table: &'a TableBytes) -> Option<&'a [u8]> {
            match table {
                TableBytes::InSource { offset, len } => self
                    .original_bytes
                    .as_ref()?
                    .as_slice()
                    .get(*offset..offset.checked_add(*len)?),
                TableBytes::Owned(bytes) => Some(bytes.as_slice()),
            }
        }

        fn hmtx_bytes(&self) -> &[u8] {
            let (off, len) = self.hmtx_range;
            if len == 0 {
                return &[];
            }
            self.original_bytes
                .as_ref()
                .map_or(&[], |b| &b.as_ref()[off..off + len])
        }

        fn vmtx_bytes(&self) -> &[u8] {
            let (off, len) = self.vmtx_range;
            if len == 0 {
                return &[];
            }
            self.original_bytes
                .as_ref()
                .map_or(&[], |b| &b.as_ref()[off..off + len])
        }

        #[allow(clippy::cast_possible_wrap)] // bounded graphics/coord/font/fixed-point/debug-marker
                                             // cast
        fn decode_glyph_inner(&self, gid: u16) -> OwnedGlyph {
            let _p = crate::probe::Probe::span("decode_glyph");
            // [az-web-lift] use get_horizontal_advance (reads hmtx directly on the web build)
            // instead of allsorts::glyph_info::advance, whose lifted ReadArray parse has an
            // un-devirt'd jump table → MISSING_BLOCK → OOB during measure.
            let horz_advance = self.get_horizontal_advance(gid);

            let mut record = OwnedGlyph {
                horz_advance,
                bounding_box: OwnedGlyphBoundingBox {
                    min_x: 0,
                    min_y: 0,
                    max_x: horz_advance as i16,
                    max_y: 0,
                },
                outline: Vec::new(),
                phantom_points: None,
                raw_points: None,
                raw_on_curve: None,
                raw_contour_ends: None,
                instructions: None,
            };

            // Resolve the `LocaGlyf` for this face. For `Loaded` that's
            // a cheap `Arc::clone`; for `Deferred` this is where the
            // actual `LocaGlyf::load` happens on first access, paid once
            // per face that ever decodes a glyph.
            let Some(loca_glyf_arc) = self.resolve_loca_glyf() else {
                // No usable loca+glyf → CFF / OpenType-PostScript font
                // (Noto Sans/Serif CJK and most .otf). Decode the glyph
                // from the `CFF ` table instead; the TrueType-only glyf
                // path below can't see these, which left every CFF glyph
                // blank on the cpurender/headless path (CJK rendered as
                // empty space with the hmtx advance still reserved).
                self.decode_cff_glyph_into(gid, &mut record);
                return record;
            };
            let Ok(mut loca_glyf) = loca_glyf_arc.lock() else {
                return record;
            };
            // (not on the web build, which draws no glyph: below)
            if !cfg!(feature = "web_lift")
                && size_of_glyf(&mut loca_glyf, gid, &self.glyph_room) == Size::TooLarge
            {
                return record;
            }

            // Visit the outline. If this is a variable font (gvar
            // table present) AND we still have source bytes (only
            // the `LocaGlyfState::Deferred` path retains them), we
            // re-derive a `VariableGlyfContext` here so default-
            // instance vs designed-instance differences land in
            // the decoded outline. The chained `if let` pattern
            // keeps `provider` and `store` in scope for the
            // visit, which the borrow checker requires (the
            // store's `Cow::Borrowed(&[u8])` tables tie its
            // lifetime to the provider).
            //
            // Eager-`from_bytes` faces (no retained bytes) and
            // non-variable fonts skip the var-context machinery
            // and decode the default instance — same behaviour as
            // before R4.
            // [az-web-lift] The lifted web layout NEVER rasterizes (it measures + positions, then
            // ships a display list to JS) — so glyph OUTLINES + TrueType hinting raw-points are
            // never needed in wasm. Decoding them (allsorts GlyfVisitorContext::visit +
            // GlyphOutlineCollector::into_outlines, whose GlyphOutlineOperation match is a 5-arm
            // jump table the remill lift doesn't devirtualize → MISSING_BLOCK → OOB) crashes the
            // measure pass. Skip BOTH decode passes on the web build; the record keeps its hmtx
            // advance/metrics (set above) which is all text measurement needs.
            if !cfg!(feature = "web_lift") {
                let mut outline_done = false;
                if self.is_variable_font {
                    if let LocaGlyfState::Deferred { bytes, .. } = &self.loca_glyf {
                        let scope = ReadScope::new(bytes);
                        if let Ok(font_data) = scope.read::<FontData<'_>>() {
                            if let Ok(provider) = font_data.table_provider(self.original_index) {
                                if let Ok(store) = VariableGlyfContextStore::read(&provider) {
                                    if let Ok(var_ctx) = VariableGlyfContext::new(&store) {
                                        let mut visitor =
                                            GlyfVisitorContext::new(&mut loca_glyf, Some(var_ctx));
                                        let mut collector = GlyphOutlineCollector::new();
                                        if visitor.visit(gid, None, &mut collector).is_ok() {
                                            record.outline = collector.into_outlines();
                                            let (min_x, min_y, max_x, max_y) =
                                                compute_outline_bbox(&record.outline);
                                            record.bounding_box = OwnedGlyphBoundingBox {
                                                min_x,
                                                min_y,
                                                max_x,
                                                max_y,
                                            };
                                            outline_done = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !outline_done {
                    let mut visitor = GlyfVisitorContext::new(&mut loca_glyf, None);
                    let mut collector = GlyphOutlineCollector::new();
                    if visitor.visit(gid, None, &mut collector).is_ok() {
                        record.outline = collector.into_outlines();
                        let (min_x, min_y, max_x, max_y) = compute_outline_bbox(&record.outline);
                        record.bounding_box = OwnedGlyphBoundingBox {
                            min_x,
                            min_y,
                            max_x,
                            max_y,
                        };
                    }
                }

                // Second pass: pull raw SimpleGlyph data for TrueType
                // bytecode hinting. LocaGlyf caches the `Arc<Glyph>`
                // internally so this lookup is cheap after the first call.
                if let Ok(glyph_arc) = loca_glyf.glyph(gid) {
                    // `is_on_curve` moved onto the `SimpleGlyphFlagExt` trait in
                    // allsorts 0.17 (SimpleGlyphFlags is now a BitFlags alias).
                    use allsorts::tables::glyf::SimpleGlyphFlagExt;
                    if let allsorts::tables::glyf::Glyph::Simple(sg) = glyph_arc.as_ref() {
                        record.raw_points =
                            Some(sg.coordinates.iter().map(|(_, pt)| (pt.0, pt.1)).collect());
                        record.raw_on_curve = Some(
                            sg.coordinates
                                .iter()
                                .map(|(f, _)| f.is_on_curve())
                                .collect(),
                        );
                        record.raw_contour_ends = Some(sg.end_pts_of_contours.clone());
                        record.instructions = Some(sg.instructions.to_vec());
                    }
                }
            } // [az-web-lift] end skip glyph outline/hinting decode on web

            record
        }

        /// Decode a single glyph outline from the `CFF ` (OpenType
        /// PostScript) table into `record`. Used for fonts with no `glyf`
        /// table — `decode_glyph_inner`'s TrueType path returns an empty
        /// outline for them, so without this every CFF glyph rasterised as
        /// blank on the CPU renderer. Notably this hit ALL CJK text: the
        /// installed Noto Sans/Serif CJK fonts are CID-keyed CFF. allsorts'
        /// `CFFOutlines` feeds the same `GlyphOutlineCollector` the glyf
        /// path uses and resolves CID-keyed local subrs internally.
        fn decode_cff_glyph_into(&self, gid: u16, record: &mut OwnedGlyph) {
            use allsorts::cff::{outline::CFFOutlines, CFF};

            if self.glyph_room.is_full() {
                return;
            }
            let Some(ref original) = self.original_bytes else {
                return;
            };
            let bytes: &[u8] = original.as_slice();
            let Ok(font_data) = ReadScope::new(bytes).read::<FontData<'_>>() else {
                return;
            };
            let Ok(provider) = font_data.table_provider(self.original_index) else {
                return;
            };
            let Ok(Some(cff_data)) = provider.table_data(tag::CFF) else {
                return;
            };
            let Ok(cff) = ReadScope::new(&cff_data).read::<CFF<'_>>() else {
                return;
            };
            if size_of_cff(&cff, gid) == Size::TooLarge {
                return;
            }
            let mut outlines = CFFOutlines { table: &cff };
            let mut collector = GlyphOutlineCollector::new();
            if outlines.visit(gid, None, &mut collector).is_ok() {
                record.outline = collector.into_outlines();
                self.glyph_room.take(record.outline.iter().map(|line| line.operations.as_slice().len()).sum());
                let (min_x, min_y, max_x, max_y) = compute_outline_bbox(&record.outline);
                record.bounding_box = OwnedGlyphBoundingBox {
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                };
            }
        }

        /// Parse PDF-specific font metrics from HEAD, HHEA, and OS/2 tables
        fn parse_pdf_font_metrics(
            font_bytes: &[u8],
            font_index: usize,
            head_table: &allsorts::tables::HeadTable,
            hhea_table: &HheaTable,
        ) -> PdfFontMetrics {
            use allsorts::{
                binary::read::ReadScope,
                font_data::FontData,
                tables::{os2::Os2, FontTableProvider},
                tag,
            };

            let scope = ReadScope::new(font_bytes);
            let font_file = scope.read::<FontData<'_>>().ok();
            let provider = font_file
                .as_ref()
                .and_then(|ff| ff.table_provider(font_index).ok());

            let os2_table = provider
                .as_ref()
                .and_then(|p| p.table_data(tag::OS_2).ok())
                .and_then(|os2_data| {
                    let data = os2_data?;
                    let scope = ReadScope::new(&data);
                    scope.read_dep::<Os2>(data.len()).ok()
                });
            // The face's own underline: the `post` table's (0 and 0 where there is none).
            let (underline_position, underline_thickness) = provider
                .as_ref()
                .and_then(|p| p.table_data(tag::POST).ok())
                .and_then(|post_data| {
                    let data = post_data?;
                    let scope = ReadScope::new(&data);
                    let post = scope.read::<allsorts::post::PostTable<'_>>().ok()?;
                    Some((post.header.underline_position, post.header.underline_thickness))
                })
                .unwrap_or((0, 0));

            // Base metrics from HEAD and HHEA (always present)
            let base = PdfFontMetrics {
                units_per_em: head_table.units_per_em,
                font_flags: head_table.flags,
                x_min: head_table.x_min,
                y_min: head_table.y_min,
                x_max: head_table.x_max,
                y_max: head_table.y_max,
                ascender: hhea_table.ascender,
                descender: hhea_table.descender,
                line_gap: hhea_table.line_gap,
                advance_width_max: hhea_table.advance_width_max,
                caret_slope_rise: hhea_table.caret_slope_rise,
                caret_slope_run: hhea_table.caret_slope_run,
                underline_position,
                underline_thickness,
                ..PdfFontMetrics::zero()
            };

            // Add OS/2 metrics if available
            os2_table.map_or(base, |os2| PdfFontMetrics {
                x_avg_char_width: os2.x_avg_char_width,
                us_weight_class: os2.us_weight_class,
                us_width_class: os2.us_width_class,
                y_strikeout_size: os2.y_strikeout_size,
                y_strikeout_position: os2.y_strikeout_position,
                fs_selection: os2.fs_selection.bits(),
                s_typo_ascender: os2.version0.as_ref().map(|v| v.s_typo_ascender),
                s_typo_descender: os2.version0.as_ref().map(|v| v.s_typo_descender),
                s_typo_line_gap: os2.version0.as_ref().map(|v| v.s_typo_line_gap),
                us_win_ascent: os2.version0.as_ref().map(|v| v.us_win_ascent),
                us_win_descent: os2.version0.as_ref().map(|v| v.us_win_descent),
                sx_height: os2.version2to4.as_ref().map(|v| v.s_x_height),
                s_cap_height: os2.version2to4.as_ref().map(|v| v.s_cap_height),
                ..base
            })
        }

        /// Returns the width of the space character in font units.
        ///
        /// This is used internally for text layout calculations.
        /// Returns `None` if the font has no space glyph or its width cannot be determined.
        fn get_space_width_internal(&self) -> Option<usize> {
            if let Some(mock) = self.mock.as_ref() {
                return mock.space_width;
            }
            let glyph_index = self.lookup_glyph_index(' ' as u32)?;

            // [az-web-lift] use get_horizontal_advance (direct hmtx on web) instead of
            // allsorts::glyph_info::advance (un-devirt'd jump table → OOB).
            Some(self.get_horizontal_advance(glyph_index) as usize)
        }

        /// Look up the glyph index for a Unicode codepoint
        pub fn lookup_glyph_index(&self, codepoint: u32) -> Option<u16> {
            let cmap = self.cmap_subtable.as_ref()?;
            cmap.map_glyph(codepoint).ok().flatten()
        }

        /// Get the horizontal advance width for a glyph in font units.
        ///
        /// Pulled straight from the `hmtx` table — no glyph-outline
        /// decode. Called once per shaped glyph per layout pass, so
        /// avoiding the lazy decode here is a meaningful win over
        /// routing through `get_or_decode_glyph`.
        pub fn get_horizontal_advance(&self, glyph_index: u16) -> u16 {
            if let Some(mock) = self.mock.as_ref() {
                return mock.glyph_advances.get(&glyph_index).copied().unwrap_or(0);
            }
            // [az-web-lift] Read the hmtx advance DIRECTLY (a plain longHorMetric table lookup)
            // instead of allsorts::glyph_info::advance, whose lifted binary `ReadArray` parse has
            // an un-devirt'd jump table → MISSING_BLOCK → OOB during text measure. Identical result
            // for non-variable fonts (the web fallback font is non-variable); native keeps the
            // allsorts path (variable-font deltas etc.).
            #[cfg(feature = "web_lift")]
            {
                let hmtx = self.hmtx_bytes();
                let num = usize::from(self.hhea_table.num_h_metrics);
                if num == 0 {
                    return 0;
                }
                let idx = (glyph_index as usize).min(num - 1);
                let off = idx * 4;
                return if off + 2 <= hmtx.len() {
                    ((hmtx[off] as u16) << 8) | (hmtx[off + 1] as u16)
                } else {
                    0
                };
            }
            #[cfg(not(feature = "web_lift"))]
            {
                allsorts::glyph_info::advance(
                    &self.maxp_table,
                    &self.hhea_table,
                    self.hmtx_bytes(),
                    glyph_index,
                )
                .unwrap_or_default()
            }
        }

        /// The face's TrueType hinting instance: `None` for CFF fonts, fonts
        /// without hinting data, clones, and faces with no source bytes.
        ///
        /// Built on the first call from the source bytes (`original_bytes`),
        /// through the same table provider the parse uses, so it is the
        /// instance the eager build at load produced; later calls return it.
        ///
        /// [az-web-lift] Never built on the web build. The lifted layout never
        /// grid-fits glyphs to a pixel raster (it measures + ships a display list
        /// to JS), so hinting is never used. Building it (`HintInstance::new`)
        /// runs the allsorts bytecode Interpreter (`Interpreter::new` +
        /// `::dispatch` — a large un-devirt'd opcode jump table the remill lift
        /// can't resolve, plus ~700 `op_*` fns of closure bloat). This is
        /// INDEPENDENT of the lift's jump-table devirt: even with a perfect lift,
        /// web has no use for hinting, and hinted advances are lower-quality
        /// output than the plain scaled advance. Native keeps real hinting.
        pub fn hint_instance(&self) -> Option<&std::sync::Mutex<allsorts::hinting::HintInstance>> {
            #[cfg(feature = "web_lift")]
            {
                None
            }
            #[cfg(not(feature = "web_lift"))]
            {
                self.hint_slot
                    .get_or_init(|| self.build_hint_instance())
                    .as_ref()
            }
        }

        /// Builds the hinting instance from `original_bytes`, choosing the table
        /// provider as `from_bytes_internal` does (the hand-rolled provider for
        /// OpenType, allsorts' otherwise).
        #[cfg(not(feature = "web_lift"))]
        fn build_hint_instance(&self) -> Option<std::sync::Mutex<allsorts::hinting::HintInstance>> {
            use allsorts::{binary::read::ReadScope, font_data::FontData, hinting::HintInstance};
            #[cfg(test)]
            audit_a8_tests::HINT_BUILDS.with(|c| c.set(c.get() + 1));
            let bytes = self.original_bytes.as_ref()?.as_slice();
            let index = self.original_index;
            let built = match ReadScope::new(bytes).read::<FontData<'_>>().ok()? {
                FontData::OpenType(otf) => {
                    if let Some(mp) = ManualTableProvider::new(bytes, index) {
                        HintInstance::new(&mp)
                    } else {
                        HintInstance::new(&otf.table_provider(index).ok()?)
                    }
                }
                other => HintInstance::new(&other.table_provider(index).ok()?),
            };
            built.ok().flatten().map(std::sync::Mutex::new)
        }

        /// Get the hinted advance width in pixels for a glyph at the given ppem.
        ///
        /// For glyphs with outlines, runs TrueType bytecode hinting to get the
        /// grid-fitted advance from phantom points. For glyphs without outlines
        /// (e.g. space), rounds the scaled advance to the pixel grid, matching
        /// `FreeType`'s behavior.
        ///
        /// Returns `None` if hinting is not available or fails.
        #[allow(clippy::cast_precision_loss)] // bounded graphics/coord/font/fixed-point/
                                              // debug-marker cast
        pub fn get_hinted_advance_px(&self, glyph_index: u16, ppem: u16) -> Option<f32> {
            // [az-web-lift] No pixel grid-fitting on the web (measure-only): return None so the
            // caller falls back to the plain scaled advance. Hard-cfg (not a runtime `if cfg!`)
            // so the whole hinting body — get_or_decode_glyph's outline path AND set_ppem →
            // allsorts Interpreter::dispatch (opcode jump table → OOB) — is removed from the lift
            // closure entirely. SEPARATE concern from the transpiler's jump-table devirt: web has
            // no use for hinted advances regardless of lift quality. Native is unchanged.
            #[cfg(feature = "web_lift")]
            {
                let _ = (glyph_index, ppem);
                None
            }
            #[cfg(not(feature = "web_lift"))]
            {
                use allsorts::hinting::f26dot6::{compute_scale, F26Dot6};
                let glyph = self.get_or_decode_glyph(glyph_index)?;

                let upem = self.font_metrics.units_per_em;
                if upem == 0 || ppem == 0 {
                    return None;
                }

                // Check if we even have a hint instance
                let hint_mutex = self.hint_instance()?;

                let scale = compute_scale(ppem, upem);
                // Round the LIVE hmtx advance, not the decoded glyph's cached
                // `horz_advance`. The space glyph is eagerly pre-cached during
                // `from_bytes_internal` before `original_bytes` is attached, so its
                // cached advance can be a stale 0; and this function only ever rounds
                // the scaled hmtx advance to the pixel grid anyway (see below), never
                // the hinted phantom point. For every correctly-decoded glyph the two
                // are identical, so this is a no-op except for the stale-space case.
                let hmtx_advance = self.get_horizontal_advance(glyph_index);
                let adv_f26dot6 = F26Dot6::from_funits(i32::from(hmtx_advance), scale);

                // A glyph with outline data prepares the interpreter for this ppem
                // (scales the CVT, runs `prep`). The advance itself is not hinted
                // (below), so its points are not scaled here: that Vec was built
                // per glyph and dropped unread.
                if glyph.raw_points.is_some()
                    && glyph.raw_on_curve.is_some()
                    && glyph.raw_contour_ends.is_some()
                {
                    let mut hint = hint_mutex.lock().ok()?;
                    hint.set_ppem(ppem, f64::from(ppem)).ok()?;
                }

                // Use the scaled advance rounded to pixel grid, NOT the hinted
                // phantom point.  Some glyph programs apply ClearType-specific SHPIX
                // adjustments to the advance phantom point that are wrong for
                // non-ClearType rendering.  The rounded scaled advance matches
                // FreeType's DEFAULT mode advance output (and, for glyphs without an
                // outline such as space, FreeType's phantom-point pre-rounding).
                let rounded = (adv_f26dot6.to_bits() + 32) & !63;
                Some(rounded as f32 / 64.0)
            } // [az-web-lift] end #[cfg(not(web_lift))] hinting body
        }

        /// Get the number of glyphs in this font
        pub const fn num_glyphs(&self) -> u16 {
            self.num_glyphs
        }

        /// Check if this font has a glyph for the given codepoint
        pub fn has_glyph(&self, codepoint: u32) -> bool {
            self.lookup_glyph_index(codepoint).is_some()
        }

        /// Get vertical metrics for a glyph (for vertical text layout).
        ///
        /// Uses vhea+vmtx tables (same binary format as hhea+hmtx).
        /// Returns None if font has no vertical metrics tables.
        #[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target
                                           // +fma; keep explicit a*b+c
        pub fn get_vertical_metrics(
            &self,
            glyph_id: u16,
        ) -> Option<crate::text3::cache::VerticalMetrics> {
            let vhea = self.vhea_table.as_ref()?;
            if self.vmtx_range.1 == 0 {
                return None;
            }
            let vert_advance = f32::from(
                allsorts::glyph_info::advance(&self.maxp_table, vhea, self.vmtx_bytes(), glyph_id)
                    .ok()?,
            );

            let units_per_em = f32::from(self.font_metrics.units_per_em);
            let scale = if units_per_em > 0.0 {
                1.0 / units_per_em
            } else {
                0.001
            };

            // Vertical bearing: approximate from glyph bbox if available
            let (bearing_x, bearing_y) =
                self.get_or_decode_glyph(glyph_id).map_or((0.0, 0.0), |g| {
                    let bbox = &g.bounding_box;
                    // tsb (top side bearing): origin_y - max_y
                    // lsb for vertical: center the glyph horizontally
                    let width = f32::from(bbox.max_x - bbox.min_x);
                    (
                        -(width / 2.0) * scale,
                        (vert_advance * scale) - (f32::from(bbox.max_y) * scale),
                    )
                });

            Some(crate::text3::cache::VerticalMetrics {
                advance: vert_advance * scale,
                bearing_x,
                bearing_y,
                origin_y: self.font_metrics.ascent * scale,
            })
        }

        /// Get layout-specific font metrics
        #[allow(clippy::suboptimal_flops)] // mul_add not guaranteed faster/available without target
                                           // +fma; keep explicit a*b+c
        pub fn get_font_metrics(&self) -> LayoutFontMetrics {
            // Ensure descent is positive (OpenType may have negative descent)
            let descent = if self.font_metrics.descent > 0.0 {
                self.font_metrics.descent
            } else {
                -self.font_metrics.descent
            };

            LayoutFontMetrics {
                ascent: self.font_metrics.ascent,
                descent,
                line_gap: self.font_metrics.line_gap,
                units_per_em: self.font_metrics.units_per_em,
                x_height: self.font_metrics.x_height,
                cap_height: self.font_metrics.cap_height,
                browser_ascent_boost: self.font_metrics.browser_ascent_boost,
            }
        }

        /// Convert the `ParsedFont` back to bytes using `allsorts::whole_font`
        /// This reconstructs the entire font from the parsed data
        ///
        /// Source bytes come from either the explicit
        /// [`ParsedFont::with_source_bytes`] handle (PDF-first
        /// construction) *or* the `LocaGlyfState::Deferred` slot
        /// installed by [`ParsedFont::from_bytes_shared`]. The
        /// production lazy path retains bytes for the lazy `LocaGlyf`
        /// loader, so PDF subsetting Just Works without an extra
        /// `with_source_bytes` call.
        ///
        /// # Arguments
        /// * `tags` - Optional list of specific table tags to include (None = all tables)
        /// # Errors
        ///
        /// Returns an error string if serializing the font fails.
        pub fn to_bytes(&self, tags: Option<&[u32]>) -> Result<Vec<u8>, String> {
            let source = self.source_bytes_for_subset().ok_or_else(|| {
                "ParsedFont::to_bytes requires source bytes; construct via \
                 ParsedFont::from_bytes_shared (production lazy path) or attach via \
                 ParsedFont::with_source_bytes"
                    .to_string()
            })?;
            let scope = ReadScope::new(source.as_slice());
            let font_file = scope.read::<FontData<'_>>().map_err(|e| e.to_string())?;
            let provider = font_file
                .table_provider(self.original_index)
                .map_err(|e| e.to_string())?;

            let tags_to_use = tags.unwrap_or(&[
                tag::CMAP,
                tag::HEAD,
                tag::HHEA,
                tag::HMTX,
                tag::MAXP,
                tag::NAME,
                tag::OS_2,
                tag::POST,
                tag::GLYF,
                tag::LOCA,
            ]);

            whole_font(&provider, tags_to_use).map_err(|e| e.to_string())
        }

        /// Create a subset font containing only the specified glyph IDs
        /// Returns the subset font bytes and a mapping from old to new glyph IDs
        ///
        /// # Arguments
        /// * `glyph_ids` - The glyph IDs to include in the subset (glyph 0/.notdef is always
        ///   included)
        /// * `cmap_target` - Target cmap format (Unicode for web, `MacRoman` for compatibility)
        ///
        /// # Returns
        /// A tuple of (`subset_font_bytes`, `glyph_mapping`) where `glyph_mapping` maps
        /// `original_glyph_id` -> (`new_glyph_id`, `original_char`)
        #[allow(clippy::cast_possible_truncation)] // bounded graphics/coord/font/fixed-point/debug-marker cast
        /// # Errors
        ///
        /// Returns an error string if subsetting the font fails.
        pub fn subset(
            &self,
            glyph_ids: &[(u16, char)],
            cmap_target: CmapTarget,
        ) -> Result<(Vec<u8>, BTreeMap<u16, (u16, char)>), String> {
            let source = self.source_bytes_for_subset().ok_or_else(|| {
                "ParsedFont::subset requires source bytes; construct via \
                 ParsedFont::from_bytes_shared (production lazy path) or attach via \
                 ParsedFont::with_source_bytes"
                    .to_string()
            })?;
            let scope = ReadScope::new(source.as_slice());
            let font_file = scope.read::<FontData<'_>>().map_err(|e| e.to_string())?;
            let provider = font_file
                .table_provider(self.original_index)
                .map_err(|e| e.to_string())?;

            // Build glyph mapping: original_id -> (new_id, char)
            let glyph_mapping: BTreeMap<u16, (u16, char)> = glyph_ids
                .iter()
                .enumerate()
                .map(|(new_id, &(original_id, ch))| (original_id, (new_id as u16, ch)))
                .collect();

            // Extract just the glyph IDs for subsetting
            let ids: Vec<u16> = glyph_ids.iter().map(|(id, _)| *id).collect();

            // Use PDF profile for embedding fonts in PDFs
            let font_bytes = allsorts_subset(&provider, &ids, &SubsetProfile::Pdf, cmap_target)
                .map_err(|e| format!("Subset error: {e:?}"))?;

            Ok((font_bytes, glyph_mapping))
        }

        /// Get the width of a glyph in font units (internal, unscaled)
        pub fn get_glyph_width_internal(&self, glyph_index: u16) -> Option<usize> {
            allsorts::glyph_info::advance(
                &self.maxp_table,
                &self.hhea_table,
                self.hmtx_bytes(),
                glyph_index,
            )
            .ok()
            .map(|s| s as usize)
        }

        /// Get the width of the space character (unscaled font units)
        #[inline]
        pub const fn get_space_width(&self) -> Option<usize> {
            self.space_width
        }

        /// Add glyph-to-text mapping to reverse cache
        /// This should be called during text shaping when we know both the source text and
        /// resulting glyphs
        pub fn cache_glyph_mapping(&mut self, glyph_id: u16, cluster_text: &str) {
            self.reverse_glyph_cache
                .insert(glyph_id, cluster_text.to_string());
        }

        /// Get the cluster text that produced a specific glyph ID
        /// Returns the original text that was shaped into this glyph (handles ligatures correctly)
        pub fn get_glyph_cluster_text(&self, glyph_id: u16) -> Option<&str> {
            self.reverse_glyph_cache.get(&glyph_id).map(String::as_str)
        }

        /// Get the first character from the cluster text for a glyph ID
        /// This is useful for PDF `ToUnicode` `CMap` generation which requires single character
        /// mappings
        pub fn get_glyph_primary_char(&self, glyph_id: u16) -> Option<char> {
            self.reverse_glyph_cache
                .get(&glyph_id)
                .and_then(|text| text.chars().next())
        }

        /// Clear the reverse glyph cache (useful for memory management)
        pub fn clear_glyph_cache(&mut self) {
            self.reverse_glyph_cache.clear();
        }

        /// Get the bounding box size of a glyph (unscaled units) - for PDF
        /// Returns (width, height) in font units
        pub fn get_glyph_bbox_size(&self, glyph_index: u16) -> Option<(i32, i32)> {
            let g = self.get_or_decode_glyph(glyph_index)?;
            let glyph_width = i32::from(g.horz_advance);
            let glyph_height = i32::from(g.bounding_box.max_y) - i32::from(g.bounding_box.min_y);
            Some((glyph_width, glyph_height))
        }
    }

    /// Compute the bounding box from collected glyph outlines.
    fn compute_outline_bbox(outlines: &[GlyphOutline]) -> (i16, i16, i16, i16) {
        let mut min_x = i16::MAX;
        let mut min_y = i16::MAX;
        let mut max_x = i16::MIN;
        let mut max_y = i16::MIN;
        let mut has_points = false;

        for outline in outlines {
            for op in outline.operations.as_slice() {
                let points: &[(i16, i16)] = match op {
                    GlyphOutlineOperation::MoveTo(m) => &[(m.x, m.y)],
                    GlyphOutlineOperation::LineTo(l) => &[(l.x, l.y)],
                    GlyphOutlineOperation::QuadraticCurveTo(q) => {
                        // Check both control and end point for bbox
                        min_x = min_x.min(q.ctrl_1_x).min(q.end_x);
                        min_y = min_y.min(q.ctrl_1_y).min(q.end_y);
                        max_x = max_x.max(q.ctrl_1_x).max(q.end_x);
                        max_y = max_y.max(q.ctrl_1_y).max(q.end_y);
                        has_points = true;
                        continue;
                    }
                    GlyphOutlineOperation::CubicCurveTo(c) => {
                        min_x = min_x.min(c.ctrl_1_x).min(c.ctrl_2_x).min(c.end_x);
                        min_y = min_y.min(c.ctrl_1_y).min(c.ctrl_2_y).min(c.end_y);
                        max_x = max_x.max(c.ctrl_1_x).max(c.ctrl_2_x).max(c.end_x);
                        max_y = max_y.max(c.ctrl_1_y).max(c.ctrl_2_y).max(c.end_y);
                        has_points = true;
                        continue;
                    }
                    GlyphOutlineOperation::ClosePath => continue,
                };
                for &(x, y) in points {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                    has_points = true;
                }
            }
        }

        if has_points {
            (min_x, min_y, max_x, max_y)
        } else {
            (0, 0, 0, 0)
        }
    }

    #[derive(Debug, Clone)]
    pub struct OwnedGlyph {
        pub bounding_box: OwnedGlyphBoundingBox,
        pub horz_advance: u16,
        pub outline: Vec<GlyphOutline>,
        pub phantom_points: Option<[Point; 4]>,
        /// Raw TrueType points in font units (for hinting). None for composite/CFF glyphs.
        pub raw_points: Option<Vec<(i16, i16)>>,
        /// On-curve flags for each raw point.
        pub raw_on_curve: Option<Vec<bool>>,
        /// Contour end-point indices (TrueType).
        pub raw_contour_ends: Option<Vec<u16>>,
        /// Per-glyph TrueType hinting instructions.
        pub instructions: Option<Vec<u8>>,
    }

    // --- ParsedFontTrait Implementation for ParsedFont ---

    impl crate::text3::cache::ShallowClone for ParsedFont {
        fn shallow_clone(&self) -> Self {
            self.clone() // ParsedFont::clone uses Arc internally, so it's shallow
        }
    }

    impl crate::text3::cache::ParsedFontTrait for ParsedFont {
        fn shape_text(
            &self,
            text: &str,
            script: crate::font_traits::Script,
            language: crate::font_traits::Language,
            direction: crate::font_traits::BidiDirection,
            style: &crate::font_traits::StyleProperties,
        ) -> Result<Vec<crate::font_traits::Glyph>, crate::font_traits::LayoutError> {
            // Call the existing shape_text_for_parsed_font method (defined in default.rs)
            crate::text3::default::shape_text_for_parsed_font(
                self, text, script, language, direction, style,
            )
        }

        fn shape_text_with(
            &self,
            text: &str,
            script: crate::font_traits::Script,
            language: crate::font_traits::Language,
            direction: crate::font_traits::BidiDirection,
            style: &crate::font_traits::StyleProperties,
            settings: &crate::settings::TextSettings,
        ) -> Result<Vec<crate::font_traits::Glyph>, crate::font_traits::LayoutError> {
            crate::text3::default::shape_text_for_parsed_font_with(
                self, text, script, language, direction, style, settings,
            )
        }

        fn get_hash(&self) -> u64 {
            self.hash
        }

        fn get_glyph_size(
            &self,
            glyph_id: u16,
            font_size_px: f32,
        ) -> Option<azul_core::geom::LogicalSize> {
            self.get_or_decode_glyph(glyph_id).map(|record| {
                let units_per_em = f32::from(self.font_metrics.units_per_em);
                let scale_factor = if units_per_em > 0.0 {
                    font_size_px / units_per_em
                } else {
                    0.01
                };
                let bbox = &record.bounding_box;
                azul_core::geom::LogicalSize {
                    width: f32::from(bbox.max_x - bbox.min_x) * scale_factor,
                    height: f32::from(bbox.max_y - bbox.min_y) * scale_factor,
                }
            })
        }

        fn glyph_ink_box(&self, glyph_id: u16) -> Option<[i16; 4]> {
            // As `FontRef` answers (`text3/default.rs`): the box of the decoded outline; a
            // glyph without an outline paints nothing. A build that decodes no outlines
            // (`web_lift`) does not know.
            if cfg!(feature = "web_lift") {
                return None;
            }
            let glyph = self.get_or_decode_glyph(glyph_id)?;
            if glyph.outline.is_empty() {
                return Some([0; 4]);
            }
            let b = &glyph.bounding_box;
            Some([b.min_x, b.min_y, b.max_x, b.max_y])
        }

        fn get_hyphen_glyph_and_advance(&self, font_size: f32) -> Option<(u16, f32)> {
            let glyph_id = self.lookup_glyph_index('-' as u32)?;
            let advance_units = self.get_horizontal_advance(glyph_id);
            let scale_factor = if self.font_metrics.units_per_em > 0 {
                font_size / f32::from(self.font_metrics.units_per_em)
            } else {
                return None;
            };
            let scaled_advance = f32::from(advance_units) * scale_factor;
            Some((glyph_id, scaled_advance))
        }

        fn get_kashida_glyph_and_advance(&self, font_size: f32) -> Option<(u16, f32)> {
            let glyph_id = self.lookup_glyph_index('\u{0640}' as u32)?;
            let advance_units = self.get_horizontal_advance(glyph_id);
            let scale_factor = if self.font_metrics.units_per_em > 0 {
                font_size / f32::from(self.font_metrics.units_per_em)
            } else {
                return None;
            };
            let scaled_advance = f32::from(advance_units) * scale_factor;
            Some((glyph_id, scaled_advance))
        }

        fn has_glyph(&self, codepoint: u32) -> bool {
            self.lookup_glyph_index(codepoint).is_some()
        }

        fn get_vertical_metrics(
            &self,
            glyph_id: u16,
        ) -> Option<crate::text3::cache::VerticalMetrics> {
            self.get_vertical_metrics(glyph_id)
        }

        fn get_font_metrics(&self) -> LayoutFontMetrics {
            self.font_metrics
        }

        fn num_glyphs(&self) -> u16 {
            self.num_glyphs
        }

        fn get_space_width(&self) -> Option<usize> {
            self.space_width
        }

        fn has_gsub_feature(&self, script: crate::font_traits::Script, tag: [u8; 4]) -> bool {
            self.has_gsub_feature_tag(
                crate::text3::default::to_opentype_script_tag(script),
                u32::from_be_bytes(tag),
            )
        }
    }

    /// Build an agg-rust `PathStorage` from an `OwnedGlyph` outline (in font units, Y-up → Y-down).
    ///
    /// Returns `None` if the glyph has no outline operations (e.g. space).
    /// The caller is responsible for applying scale and translation transforms.
    #[cfg(feature = "cpurender")]
    #[must_use]
    pub fn build_glyph_path(glyph: &OwnedGlyph) -> Option<agg_rust::path_storage::PathStorage> {
        use agg_rust::{basics::PATH_FLAGS_NONE, path_storage::PathStorage};

        let mut path = PathStorage::new();
        let mut has_ops = false;
        for outline in &glyph.outline {
            for op in outline.operations.as_slice() {
                has_ops = true;
                match op {
                    GlyphOutlineOperation::MoveTo(OutlineMoveTo { x, y }) => {
                        path.move_to(f64::from(*x), -f64::from(*y));
                    }
                    GlyphOutlineOperation::LineTo(OutlineLineTo { x, y }) => {
                        path.line_to(f64::from(*x), -f64::from(*y));
                    }
                    GlyphOutlineOperation::QuadraticCurveTo(OutlineQuadTo {
                        ctrl_1_x,
                        ctrl_1_y,
                        end_x,
                        end_y,
                    }) => {
                        path.curve3(
                            f64::from(*ctrl_1_x),
                            -f64::from(*ctrl_1_y),
                            f64::from(*end_x),
                            -f64::from(*end_y),
                        );
                    }
                    GlyphOutlineOperation::CubicCurveTo(OutlineCubicTo {
                        ctrl_1_x,
                        ctrl_1_y,
                        ctrl_2_x,
                        ctrl_2_y,
                        end_x,
                        end_y,
                    }) => {
                        path.curve4(
                            f64::from(*ctrl_1_x),
                            -f64::from(*ctrl_1_y),
                            f64::from(*ctrl_2_x),
                            -f64::from(*ctrl_2_y),
                            f64::from(*end_x),
                            -f64::from(*end_y),
                        );
                    }
                    GlyphOutlineOperation::ClosePath => {
                        path.close_polygon(PATH_FLAGS_NONE);
                    }
                }
            }
        }
        if !has_ops {
            return None;
        }
        Some(path)
    }

    #[cfg(test)]
    mod autotest_generated {
        //! Adversarial unit tests generated by the autotest fleet.
        //!
        //! Lives inside `mod parsed` (not at file scope) so it can reach the
        //! private sfnt scanner (`manual_be16` / `manual_be32` /
        //! `ManualTableProvider`), the outline collector, and the private
        //! `ParsedFont` getters.

        use allsorts::tables::SfntVersion;

        use super::*;

        /// Positive control: the built-in `Azul Mock Mono` TrueType font.
        /// 13 tables, `glyf` outlines (no CFF), no `vhea`/`vmtx`, upem 1000,
        /// 96 glyphs, GSUB + GPOS + GDEF present (empty lists, presence-only).
        const MOCK_MONO: &[u8] = crate::text3::mock_fonts::MOCK_MONO_TTF;

        fn parse_mock() -> ParsedFont {
            let mut warnings = Vec::new();
            ParsedFont::from_bytes(MOCK_MONO, 0, &mut warnings)
                .expect("Azul Mock Mono must parse (positive control)")
        }

        fn mock_shared() -> ParsedFont {
            let bytes = Arc::new(rust_fontconfig::FontBytes::Owned(Arc::from(
                MOCK_MONO.to_vec(),
            )));
            let mut warnings = Vec::new();
            ParsedFont::from_bytes_shared(bytes, 0, &mut warnings)
                .expect("from_bytes_shared must parse the positive control")
        }

        fn plain_metrics() -> LayoutFontMetrics {
            LayoutFontMetrics {
                ascent: 800.0,
                descent: -200.0,
                line_gap: 0.0,
                units_per_em: 1000,
                x_height: None,
                cap_height: None,
                browser_ascent_boost: false,
            }
        }

        fn plain_hhea() -> HheaTable {
            HheaTable {
                ascender: 800,
                descender: -200,
                line_gap: 0,
                advance_width_max: 1000,
                min_left_side_bearing: 0,
                min_right_side_bearing: 0,
                x_max_extent: 0,
                caret_slope_rise: 1,
                caret_slope_run: 0,
                caret_offset: 0,
                num_h_metrics: 0,
            }
        }

        /// A hand-built `ParsedFont` with no tables, no cmap and no source
        /// bytes — the "default / empty / extreme instance" every getter has
        /// to survive.
        fn synthetic_font(num_glyphs: u16, mock: Option<Box<MockFont>>) -> ParsedFont {
            ParsedFont {
                hash: 0,
                font_metrics: plain_metrics(),
                pdf_font_metrics: PdfFontMetrics::zero(),
                num_glyphs,
                hhea_table: plain_hhea(),
                hmtx_range: (0, 0),
                vmtx_range: (0, 0),
                vhea_table: None,
                maxp_table: MaxpTable {
                    num_glyphs,
                    version1_sub_table: None,
                },
                gsub_bytes: None,
                gsub_cache_lazy: std::sync::OnceLock::new(),
                gpos_bytes: None,
                gpos_cache_lazy: std::sync::OnceLock::new(),
                opt_gdef_table: None,
                opt_kern_table: None,
                last_used: Arc::new(std::sync::atomic::AtomicU64::new(0)),
                is_variable_font: false,
                tracking: None,
                glyph_cache: Arc::new(rust_fontconfig::StLock::new(BTreeMap::new())),
                glyph_room: Arc::new(Room::of_font(0)),
                loca_glyf: LocaGlyfState::Loaded(None),
                space_width: None,
                cmap_subtable: None,
                mock,
                reverse_glyph_cache: BTreeMap::new(),
                original_bytes: None,
                original_index: 0,
                index_to_cid: BTreeMap::new(),
                font_type: FontType::TrueType,
                font_name: None,
                hint_slot: std::sync::OnceLock::from(None),
            }
        }

        // ---------------------------------------------------------------
        // manual_be16 / manual_be32 (numeric)
        // ---------------------------------------------------------------

        #[test]
        fn manual_be16_zero_max_and_offset() {
            assert_eq!(manual_be16(&[0x00, 0x00], 0), 0);
            assert_eq!(manual_be16(&[0xFF, 0xFF], 0), 0xFFFF);
            assert_eq!(manual_be16(&[0x12, 0x34], 0), 0x1234);
            // the widest 16-bit value still fits the u32 return: no truncation
            assert_eq!(
                manual_be16(&[0xAA, 0xBB, 0xFF, 0xFF], 2),
                u32::from(u16::MAX)
            );
            // offsets address the right bytes, not the first ones
            assert_eq!(manual_be16(&[0xAA, 0xBB, 0x00, 0x01], 2), 1);
        }

        #[test]
        fn manual_be32_zero_max_and_known_tags() {
            assert_eq!(manual_be32(&[0, 0, 0, 0], 0), 0);
            // saturating the whole word must not overflow the u32 accumulator
            assert_eq!(manual_be32(&[0xFF, 0xFF, 0xFF, 0xFF], 0), u32::MAX);
            assert_eq!(manual_be32(b"ttcf", 0), 0x7474_6366);
            assert_eq!(manual_be32(&[0x00, 0x01, 0x00, 0x00], 0), 0x0001_0000);
            assert_eq!(manual_be32(&[0xEE, 0x00, 0x01, 0x00, 0x00], 1), 0x0001_0000);
            // high bit set: the shift must stay unsigned (no sign extension)
            assert_eq!(manual_be32(&[0x80, 0x00, 0x00, 0x00], 0), 0x8000_0000);
        }

        // ---------------------------------------------------------------
        // ManualTableProvider (parser)
        // ---------------------------------------------------------------

        #[test]
        fn manual_table_provider_rejects_short_input() {
            assert!(ManualTableProvider::new(&[], 0).is_none()); // empty
            assert!(ManualTableProvider::new(b"   ", 0).is_none()); // whitespace-only
            assert!(ManualTableProvider::new(b"  \t\n", 0).is_none());
            assert!(ManualTableProvider::new(&[0xFF, 0xFE, 0x00], 0).is_none()); // invalid utf8
            assert!(ManualTableProvider::new(&[0u8; 11], 0).is_none()); // one byte short
            assert!(ManualTableProvider::new(&[0u8; 12], 0).is_some()); // exact minimum
        }

        #[test]
        fn manual_table_provider_garbage_header_terminates() {
            // numTables reads back 0xFFFF but every record is past the end of the
            // buffer: the scan must break immediately instead of walking off it.
            let data = [0xFFu8; 12];
            let p = ManualTableProvider::new(&data, 0).expect("12 bytes form an offset table");
            assert_eq!(p.num, 0xFFFF);
            assert!(p.table_data(tag::HEAD).unwrap().is_none());
            assert!(!p.has_table(tag::GLYF));
            // table_tags always leads with the 0xFADE sentinel, then stops at the end
            assert_eq!(p.table_tags().unwrap(), vec![0x0000_FADE]);
        }

        #[test]
        fn manual_table_provider_ttc_index_out_of_range_is_none() {
            let mut data = b"ttcf".to_vec();
            data.extend_from_slice(&[0x00, 0x01, 0x00, 0x00]); // version 1.0
            data.extend_from_slice(&1u32.to_be_bytes()); // numFonts = 1
            data.extend_from_slice(&0u32.to_be_bytes()); // offset[0]

            assert!(ManualTableProvider::new(&data, 0).is_some());
            // index >= numFonts short-circuits *before* the `12 + font_index * 4`
            // arithmetic, so even usize::MAX cannot overflow it
            assert!(ManualTableProvider::new(&data, 1).is_none());
            assert!(ManualTableProvider::new(&data, 999_999).is_none());
            assert!(ManualTableProvider::new(&data, usize::MAX).is_none());
        }

        #[test]
        fn manual_table_provider_ttc_offset_past_end_is_none() {
            let mut data = b"ttcf".to_vec();
            data.extend_from_slice(&[0x00, 0x01, 0x00, 0x00]);
            data.extend_from_slice(&1u32.to_be_bytes());
            data.extend_from_slice(&u32::MAX.to_be_bytes()); // offset[0] = 4 GiB
            assert!(ManualTableProvider::new(&data, 0).is_none());
        }

        #[test]
        fn manual_table_provider_table_record_past_end_yields_none() {
            // One record whose (offset, length) points past the buffer: the
            // checked_add + bounds filter must turn it into None, not an OOB slice.
            let mut data = vec![0u8; 12 + 16];
            data[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes()); // sfnt version
            data[4..6].copy_from_slice(&1u16.to_be_bytes()); // numTables = 1
            data[12..16].copy_from_slice(&tag::HEAD.to_be_bytes()); // tag
            data[20..24].copy_from_slice(&u32::MAX.to_be_bytes()); // offset = 4 GiB
            data[24..28].copy_from_slice(&u32::MAX.to_be_bytes()); // length = 4 GiB
            let p = ManualTableProvider::new(&data, 0).unwrap();
            assert!(p.table_data(tag::HEAD).unwrap().is_none());
            assert!(!p.has_table(tag::HEAD));
        }

        #[test]
        fn manual_table_provider_one_megabyte_of_zeros_terminates() {
            let data = vec![0u8; 1_000_000];
            let p = ManualTableProvider::new(&data, 0).expect("zeros form a degenerate header");
            assert_eq!(p.num, 0); // numTables = 0: nothing to scan
            assert!(p.table_data(tag::HEAD).unwrap().is_none());
            assert_eq!(p.sfnt_version(), 0);
        }

        #[test]
        fn manual_table_provider_reads_a_real_font() {
            let p =
                ManualTableProvider::new(MOCK_MONO, 0).expect("a real TTF must produce a provider");
            assert_eq!(p.sfnt_version(), 0x0001_0000);
            assert_eq!(p.num, 13);
            assert!(p.has_table(tag::HEAD));
            assert!(p.has_table(tag::GLYF) && p.has_table(tag::LOCA));
            assert!(!p.has_table(tag::CFF)); // Azul Mock Mono is TrueType, not OpenType-PostScript

            let head = p
                .table_data(tag::HEAD)
                .unwrap()
                .expect("head must be present");
            // head.magicNumber sits at offset 12 and is fixed by the spec
            assert_eq!(manual_be32(head.as_ref(), 12), 0x5F0F_3CF5);

            let tags = p.table_tags().unwrap();
            assert_eq!(tags[0], 0x0000_FADE); // diagnostic sentinel
            assert_eq!(tags.len(), 14); // sentinel + 13 records
            assert!(tags.contains(&tag::GLYF));
        }

        // ---------------------------------------------------------------
        // monotonic_now_nanos
        // ---------------------------------------------------------------

        #[test]
        fn monotonic_now_nanos_never_goes_backwards() {
            let a = monotonic_now_nanos();
            let b = monotonic_now_nanos();
            assert!(b >= a, "clock went backwards: {a} -> {b}");
            // the `as u64` truncation cannot wrap in any realistic process lifetime
            assert!(b < 60 * 60 * 1_000_000_000);
        }

        // ---------------------------------------------------------------
        // GlyphOutlineCollector
        // ---------------------------------------------------------------

        #[test]
        fn glyph_outline_collector_new_is_empty() {
            assert!(GlyphOutlineCollector::new().into_outlines().is_empty());
        }

        #[test]
        fn glyph_outline_collector_flushes_an_unclosed_contour() {
            let mut c = GlyphOutlineCollector::new();
            c.move_to(Vector2F::new(1.0, 2.0));
            c.line_to(Vector2F::new(3.0, 4.0));
            // no close(): into_outlines must still flush the pending contour
            let outlines = c.into_outlines();
            assert_eq!(outlines.len(), 1);
            assert_eq!(outlines[0].operations.as_slice().len(), 2);
        }

        #[test]
        fn glyph_outline_collector_splits_contours_on_move_to() {
            let mut c = GlyphOutlineCollector::new();
            c.move_to(Vector2F::new(0.0, 0.0));
            c.line_to(Vector2F::new(10.0, 0.0));
            c.close();
            // close() already flushed, so this move_to must not emit an empty contour
            c.move_to(Vector2F::new(0.0, 0.0));
            c.quadratic_curve_to(Vector2F::new(1.0, 1.0), Vector2F::new(2.0, 2.0));
            c.cubic_curve_to(
                LineSegment2F::new(Vector2F::new(1.0, 1.0), Vector2F::new(2.0, 2.0)),
                Vector2F::new(3.0, 3.0),
            );
            let outlines = c.into_outlines();
            assert_eq!(outlines.len(), 2);
            assert_eq!(outlines[0].operations.as_slice().len(), 3); // move, line, close
            assert_eq!(outlines[1].operations.as_slice().len(), 3); // move, quad, cubic
        }

        #[test]
        fn glyph_outline_collector_saturates_nan_and_infinite_coordinates() {
            // allsorts hands us f32s; the `as i16` casts in the sink saturate
            // (NaN -> 0, ±inf -> i16::MAX/MIN) rather than wrapping or trapping.
            let mut c = GlyphOutlineCollector::new();
            c.move_to(Vector2F::new(f32::NAN, f32::INFINITY));
            c.line_to(Vector2F::new(f32::NEG_INFINITY, 1e30));
            let outlines = c.into_outlines();
            let ops = outlines[0].operations.as_slice();
            if let GlyphOutlineOperation::MoveTo(m) = &ops[0] {
                assert_eq!(m.x, 0); // NaN -> 0
                assert_eq!(m.y, i16::MAX); // +inf saturates
            } else {
                panic!("first op must be a MoveTo");
            }
            if let GlyphOutlineOperation::LineTo(l) = &ops[1] {
                assert_eq!(l.x, i16::MIN); // -inf saturates
                assert_eq!(l.y, i16::MAX); // 1e30 saturates
            } else {
                panic!("second op must be a LineTo");
            }
        }

        // ---------------------------------------------------------------
        // compute_outline_bbox
        // ---------------------------------------------------------------

        #[test]
        fn compute_outline_bbox_without_points_is_zero_not_the_sentinel_seed() {
            assert_eq!(compute_outline_bbox(&[]), (0, 0, 0, 0));
            let only_close = GlyphOutline {
                operations: vec![GlyphOutlineOperation::ClosePath].into(),
            };
            // ClosePath contributes no points: must not leak the
            // (i16::MAX, i16::MAX, i16::MIN, i16::MIN) accumulator seed
            assert_eq!(
                compute_outline_bbox(std::slice::from_ref(&only_close)),
                (0, 0, 0, 0)
            );
        }

        #[test]
        fn compute_outline_bbox_covers_control_points_and_i16_extremes() {
            let outline = GlyphOutline {
                operations: vec![
                    GlyphOutlineOperation::MoveTo(OutlineMoveTo {
                        x: i16::MIN,
                        y: i16::MAX,
                    }),
                    GlyphOutlineOperation::LineTo(OutlineLineTo { x: 0, y: 0 }),
                    GlyphOutlineOperation::QuadraticCurveTo(OutlineQuadTo {
                        ctrl_1_x: 5,
                        ctrl_1_y: -5,
                        end_x: 6,
                        end_y: -6,
                    }),
                    GlyphOutlineOperation::CubicCurveTo(OutlineCubicTo {
                        ctrl_1_x: i16::MAX,
                        ctrl_1_y: i16::MIN,
                        ctrl_2_x: 0,
                        ctrl_2_y: 0,
                        end_x: 1,
                        end_y: 1,
                    }),
                    GlyphOutlineOperation::ClosePath,
                ]
                .into(),
            };
            // control points participate in the bbox, and the i16 extremes must not wrap
            assert_eq!(
                compute_outline_bbox(std::slice::from_ref(&outline)),
                (i16::MIN, i16::MIN, i16::MAX, i16::MAX)
            );
        }

        #[test]
        fn compute_outline_bbox_spans_every_contour() {
            let a = GlyphOutline {
                operations: vec![GlyphOutlineOperation::MoveTo(OutlineMoveTo {
                    x: -10,
                    y: -10,
                })]
                .into(),
            };
            let b = GlyphOutline {
                operations: vec![GlyphOutlineOperation::LineTo(OutlineLineTo {
                    x: 20,
                    y: 30,
                })]
                .into(),
            };
            assert_eq!(compute_outline_bbox(&[a, b]), (-10, -10, 20, 30));
        }

        // ---------------------------------------------------------------
        // PdfFontMetrics
        // ---------------------------------------------------------------

        #[test]
        fn pdf_font_metrics_zero_never_divides_by_zero() {
            let z = PdfFontMetrics::zero();
            assert_eq!(z.units_per_em, 1000); // callers divide by this: never 0
            assert_eq!(z.ascender, 0);
            assert_eq!(z.descender, 0);
            assert_eq!(z.line_gap, 0);
            assert_eq!(z.advance_width_max, 0);
            assert_eq!(z.us_weight_class, 0);
            assert_eq!(z.y_strikeout_position, 0);
            assert_eq!(PdfFontMetrics::default(), z); // Default is the neutral element
            let copied = z; // Copy: the zero value is trivially duplicable
            assert_eq!(copied, z);
        }

        // ---------------------------------------------------------------
        // SubsetFont::subset_text
        // ---------------------------------------------------------------

        #[test]
        fn subset_text_with_an_empty_mapping_drops_everything() {
            let f = SubsetFont {
                bytes: Vec::new(),
                glyph_mapping: BTreeMap::new(),
            };
            assert_eq!(f.subset_text(""), "");
            assert_eq!(f.subset_text("hello"), "");
            // emoji + combining mark: multibyte input must not panic or slice mid-char
            assert_eq!(f.subset_text("\u{1F600}e\u{0301}"), "");
        }

        #[test]
        fn subset_text_remaps_chars_to_their_new_gids() {
            let mut m = BTreeMap::new();
            m.insert(40u16, (65u16, 'A')); // old gid 40 -> new gid 65 -> U+0041
            m.insert(41u16, (66u16, 'B'));
            let f = SubsetFont {
                bytes: Vec::new(),
                glyph_mapping: m,
            };
            assert_eq!(f.subset_text("AB"), "AB");
            assert_eq!(f.subset_text("BA"), "BA");
            assert_eq!(f.subset_text("A?B"), "AB"); // unmapped chars are dropped
        }

        #[test]
        fn subset_text_gid_boundaries() {
            let mut m = BTreeMap::new();
            m.insert(1u16, (0u16, 'x')); // new gid 0 -> U+0000
            m.insert(2u16, (0xD800u16, 'y')); // surrogate: char::from_u32 -> None
            m.insert(3u16, (u16::MAX, 'z')); // U+FFFF is a valid scalar value
            let f = SubsetFont {
                bytes: Vec::new(),
                glyph_mapping: m,
            };
            assert_eq!(f.subset_text("x"), "\u{0}");
            assert_eq!(f.subset_text("y"), ""); // a surrogate gid is silently dropped
            assert_eq!(f.subset_text("z"), "\u{FFFF}");
            assert_eq!(f.subset_text("xyz"), "\u{0}\u{FFFF}");
        }

        #[test]
        fn subset_text_long_input_terminates() {
            let mut m = BTreeMap::new();
            m.insert(7u16, (97u16, 'a'));
            let f = SubsetFont {
                bytes: Vec::new(),
                glyph_mapping: m,
            };
            assert_eq!(f.subset_text(&"a".repeat(100_000)).len(), 100_000);
        }

        // ---------------------------------------------------------------
        // FontParseWarning
        // ---------------------------------------------------------------

        #[test]
        fn font_parse_warning_constructors_preserve_severity_and_message() {
            let empty = FontParseWarning::info(String::new());
            assert_eq!(empty.severity, FontParseWarningSeverity::Info);
            assert!(empty.message.is_empty());

            let unicode = FontParseWarning::warning("\u{1F4A5} e\u{0301}\u{202E}".to_string());
            assert_eq!(unicode.severity, FontParseWarningSeverity::Warning);
            assert_eq!(unicode.message, "\u{1F4A5} e\u{0301}\u{202E}");

            let huge = FontParseWarning::error("x".repeat(1_000_000));
            assert_eq!(huge.severity, FontParseWarningSeverity::Error);
            assert_eq!(huge.message.len(), 1_000_000);

            // severity is part of the identity: same message, different level
            assert_ne!(
                FontParseWarning::error("boom".to_string()),
                FontParseWarning::warning("boom".to_string())
            );
        }

        // ---------------------------------------------------------------
        // MockFont (constructors)
        // ---------------------------------------------------------------

        #[test]
        fn mock_font_new_defaults_and_extreme_metrics() {
            let m = MockFont::new(plain_metrics());
            assert_eq!(m.space_width, Some(10)); // documented default
            assert!(m.glyph_advances.is_empty());
            assert!(m.glyph_sizes.is_empty());
            assert!(m.glyph_indices.is_empty());

            // metrics are stored verbatim: no normalisation, no panic on NaN/inf/0-upem
            let extreme = MockFont::new(LayoutFontMetrics {
                ascent: f32::INFINITY,
                descent: f32::NAN,
                line_gap: f32::MIN,
                units_per_em: 0,
                x_height: Some(f32::MAX),
                cap_height: None,
                browser_ascent_boost: false,
            });
            assert!(extreme.font_metrics.ascent.is_infinite());
            assert!(extreme.font_metrics.descent.is_nan());
            assert_eq!(extreme.font_metrics.units_per_em, 0);
            assert_eq!(extreme.space_width, Some(10));
        }

        #[test]
        fn mock_font_builders_store_boundary_values() {
            let m = MockFont::new(plain_metrics())
                .with_space_width(usize::MAX)
                .with_glyph_advance(0, 0)
                .with_glyph_advance(u16::MAX, u16::MAX)
                .with_glyph_size(u16::MAX, (i32::MIN, i32::MAX))
                .with_glyph_index(0, 0)
                .with_glyph_index(u32::MAX, u16::MAX); // not a scalar value: stored anyway

            assert_eq!(m.space_width, Some(usize::MAX));
            assert_eq!(m.glyph_advances.len(), 2);
            assert_eq!(m.glyph_advances.get(&u16::MAX), Some(&u16::MAX));
            assert_eq!(m.glyph_sizes.get(&u16::MAX), Some(&(i32::MIN, i32::MAX)));
            assert_eq!(m.glyph_indices.len(), 2);
            assert_eq!(m.glyph_indices.get(&u32::MAX), Some(&u16::MAX));

            // last write wins, and an overwrite must not grow the map
            let m = m.with_glyph_advance(u16::MAX, 7).with_space_width(0);
            assert_eq!(m.glyph_advances.get(&u16::MAX), Some(&7));
            assert_eq!(m.glyph_advances.len(), 2);
            assert_eq!(m.space_width, Some(0));
        }

        // ---------------------------------------------------------------
        // ParsedFont::from_bytes (parser)
        // ---------------------------------------------------------------

        #[test]
        fn from_bytes_rejects_malformed_input() {
            let cases: Vec<(&str, Vec<u8>)> = vec![
                ("empty", Vec::new()),
                ("whitespace_only", b"   \t\n".to_vec()),
                ("garbage", (0u8..=255).cycle().take(4096).collect()),
                ("invalid_utf8", vec![0xFF, 0xFE, 0x00]),
                ("header_only", MOCK_MONO[..12].to_vec()),
                ("truncated_font", MOCK_MONO[..64].to_vec()),
                ("half_a_font", MOCK_MONO[..MOCK_MONO.len() / 2].to_vec()),
                ("one_megabyte_of_nuls", vec![0u8; 1_000_000]),
                ("ttcf_junk", {
                    let mut v = b"ttcf".to_vec();
                    v.extend_from_slice(&[0xABu8; 1024].repeat(1000));
                    v
                }),
            ];
            for (name, bytes) in cases {
                let mut warnings = Vec::new();
                assert!(
                    ParsedFont::from_bytes(&bytes, 0, &mut warnings).is_none(),
                    "{name} must not parse into a font"
                );
            }
        }

        #[test]
        fn from_bytes_appends_a_warning_on_failure() {
            let mut warnings = Vec::new();
            assert!(ParsedFont::from_bytes(&[], 0, &mut warnings).is_none());
            assert!(!warnings.is_empty(), "a failed parse must explain itself");
            assert!(warnings
                .iter()
                .any(|w| w.severity == FontParseWarningSeverity::Error));

            // the caller's vec is appended to, never cleared
            let before = warnings.len();
            assert!(ParsedFont::from_bytes(&[0xFF; 3], 0, &mut warnings).is_none());
            assert!(warnings.len() > before);
        }

        #[test]
        fn from_bytes_parses_the_positive_control() {
            let font = parse_mock();
            assert_eq!(font.num_glyphs(), 96);
            assert_eq!(font.num_glyphs(), font.maxp_table.num_glyphs);
            assert_eq!(font.font_metrics.units_per_em, 1000);
            assert!(font.font_metrics.ascent > 0.0);
            assert_eq!(font.font_type, FontType::TrueType);
            assert_eq!(font.original_index, 0);
            assert_eq!(font.pdf_font_metrics.units_per_em, 1000);
            assert!(font.pdf_font_metrics.x_max > font.pdf_font_metrics.x_min);
            assert!(font.cmap_subtable.is_some());
            assert!(font.gsub_bytes.is_some() && font.gpos_bytes.is_some());
            assert!(font.hmtx_range.1 > 0, "hmtx must be located in the source");
            assert_eq!(
                font.vmtx_range,
                (0, 0),
                "Azul Mock Mono has no vertical metrics"
            );
            assert!(!font.is_variable_font);
        }

        #[test]
        fn from_bytes_with_an_out_of_range_font_index_is_deterministic() {
            let baseline = parse_mock();
            let mut warnings = Vec::new();
            // Azul Mock Mono is a single face, not a .ttc: the manual provider ignores the index
            // rather than rejecting it. What must NOT happen is a panic or a
            // `12 + font_index * 4` overflow.
            if let Some(font) = ParsedFont::from_bytes(MOCK_MONO, usize::MAX, &mut warnings) {
                assert_eq!(font.num_glyphs(), baseline.num_glyphs());
                assert_eq!(font.original_index, usize::MAX);
                assert_ne!(
                    font.hash, baseline.hash,
                    "font_index feeds the identity hash"
                );
            }
        }

        #[test]
        fn from_bytes_internal_deferred_flag_skips_the_eager_loca_glyf_load() {
            let mut warnings = Vec::new();
            let eager = ParsedFont::from_bytes_internal(MOCK_MONO, 0, &mut warnings, false)
                .expect("eager parse");
            assert!(matches!(eager.loca_glyf, LocaGlyfState::Loaded(Some(_))));

            let deferred = ParsedFont::from_bytes_internal(MOCK_MONO, 0, &mut warnings, true)
                .expect("deferred parse");
            // deferring leaves the slot empty for from_bytes_shared to overwrite
            assert!(matches!(deferred.loca_glyf, LocaGlyfState::Loaded(None)));
            assert_eq!(eager.num_glyphs(), deferred.num_glyphs());
            assert_eq!(eager.hash, deferred.hash);
        }

        // ---------------------------------------------------------------
        // cmap lookups (numeric / predicate)
        // ---------------------------------------------------------------

        #[test]
        fn lookup_glyph_index_handles_codepoint_extremes() {
            let font = parse_mock();
            assert!(font.lookup_glyph_index('A' as u32).is_some());

            // 0, the last valid scalar value, and values beyond the Unicode range must
            // all resolve deterministically without panicking
            for cp in [0u32, 0x0010_FFFF, 0x0011_0000, u32::MAX / 2, u32::MAX] {
                let first = font.lookup_glyph_index(cp);
                assert_eq!(first, font.lookup_glyph_index(cp), "cp {cp} must be stable");
                // has_glyph is defined as lookup_glyph_index().is_some()
                assert_eq!(first.is_some(), font.has_glyph(cp));
            }
            assert!(!font.has_glyph(0x0010_FFFF));
            assert!(!font.has_glyph(u32::MAX));
        }

        // ---------------------------------------------------------------
        // advances (numeric)
        // ---------------------------------------------------------------

        #[test]
        fn get_horizontal_advance_saturates_out_of_range_gids() {
            let font = parse_mock();
            let gid_a = font
                .lookup_glyph_index('A' as u32)
                .expect("'A' is in Azul Mock Mono");
            assert!(font.get_horizontal_advance(gid_a) > 0);

            // out-of-range gid: allsorts short-circuits to 0 rather than erroring
            assert!(font.num_glyphs() < u16::MAX);
            assert_eq!(font.get_horizontal_advance(font.num_glyphs()), 0);
            assert_eq!(font.get_horizontal_advance(u16::MAX), 0);
        }

        #[test]
        fn get_glyph_width_internal_matches_hmtx_and_never_panics() {
            let font = parse_mock();
            let gid_a = font.lookup_glyph_index('A' as u32).unwrap();
            assert_eq!(
                font.get_glyph_width_internal(gid_a),
                Some(usize::from(font.get_horizontal_advance(gid_a)))
            );
            // an out-of-range gid yields Some(0) (allsorts returns Ok(0)), never None/panic
            assert_eq!(font.get_glyph_width_internal(u16::MAX), Some(0));
            assert_eq!(font.get_glyph_width_internal(font.num_glyphs()), Some(0));
        }

        #[test]
        fn space_width_is_cached_at_parse_time() {
            let font = parse_mock();
            let space_gid = font
                .lookup_glyph_index(' ' as u32)
                .expect("Azul Mock Mono has a space glyph");
            let live = usize::from(font.get_horizontal_advance(space_gid));
            assert!(live > 0, "the live hmtx advance for space must be non-zero");

            let cached = font
                .get_space_width()
                .expect("space_width is populated at parse time");
            // NOTE: `space_width` is computed inside `from_bytes_internal`, *before* the
            // source bytes are attached, so hmtx is unreadable at that point and the
            // cached value can legitimately read back 0 (see the comment there).
            assert!(
                cached == 0 || cached == live,
                "space_width must be 0 (stale) or the hmtx advance; got {cached} vs {live}"
            );
            assert_eq!(font.get_space_width(), font.space_width);
        }

        #[test]
        fn get_hinted_advance_px_rejects_degenerate_inputs() {
            let font = parse_mock();
            let gid = font.lookup_glyph_index('A' as u32).unwrap();

            // ppem 0 would divide by zero when computing the scale
            assert!(font.get_hinted_advance_px(gid, 0).is_none());
            // out-of-range gid is gated by get_or_decode_glyph
            assert!(font.get_hinted_advance_px(u16::MAX, 16).is_none());
            assert!(font.get_hinted_advance_px(font.num_glyphs(), 16).is_none());

            // extreme ppem must not overflow the F26Dot6 fixed-point math; whatever
            // comes back is a finite, non-negative, whole-pixel value
            for ppem in [1u16, 16, 255, 4096, u16::MAX] {
                if let Some(px) = font.get_hinted_advance_px(gid, ppem) {
                    assert!(px.is_finite(), "ppem {ppem} produced {px}");
                    assert!(px >= 0.0, "ppem {ppem} produced {px}");
                    assert!(
                        (px - px.trunc()).abs() < f32::EPSILON,
                        "the advance is rounded to the whole-pixel grid, got {px}"
                    );
                }
            }
        }

        // ---------------------------------------------------------------
        // glyph decode + lazy cache
        // ---------------------------------------------------------------

        #[test]
        fn get_or_decode_glyph_bounds_and_cache_identity() {
            let font = parse_mock();
            assert!(font.num_glyphs() > 1);

            // gid >= num_glyphs is refused before any decode is attempted
            assert!(font.get_or_decode_glyph(font.num_glyphs()).is_none());
            assert!(font.get_or_decode_glyph(u16::MAX).is_none());

            let a = font.get_or_decode_glyph(0).expect(".notdef must decode");
            let b = font
                .get_or_decode_glyph(0)
                .expect("the cache must hand it back");
            assert!(Arc::ptr_eq(&a, &b), "a second call must hit the cache");

            let snap = font.glyph_cache_snapshot();
            assert!(Arc::ptr_eq(snap.get(&0).expect("gid 0 is cached"), &a));
            assert!(!snap.contains_key(&font.num_glyphs()));
        }

        #[test]
        fn get_or_decode_glyph_stamps_the_lru_clock() {
            let font = parse_mock();
            assert_eq!(font.last_used_nanos(), 0, "an untouched face reports 0");
            let _ = font.get_or_decode_glyph(0);
            let t = font.last_used_nanos();
            assert!(t > 0, "decoding must stamp last_used");
            let _ = font.get_or_decode_glyph(1);
            assert!(
                font.last_used_nanos() >= t,
                "the stamp must not go backwards"
            );
        }

        #[test]
        fn prime_glyph_cache_decodes_every_glyph_and_is_idempotent() {
            let mut font = parse_mock();
            // the lazy cache starts with the space's stub only (`measure_space`)
            let space = font.lookup_glyph_index(' ' as u32).expect("a space");
            assert_eq!(font.glyph_cache_snapshot().keys().copied().collect::<Vec<_>>(), [space]);

            font.prime_glyph_cache();
            let snap = font.glyph_cache_snapshot();
            assert_eq!(snap.len(), usize::from(font.num_glyphs()));
            assert!(snap.contains_key(&0));
            assert!(
                !snap.contains_key(&font.num_glyphs()),
                "never decodes past the end"
            );

            let mut seen = 0usize;
            let mut max_gid = 0u16;
            font.for_each_decoded_glyph(|gid, _| {
                seen += 1;
                max_gid = max_gid.max(gid);
            });
            assert_eq!(seen, snap.len());
            assert_eq!(max_gid, font.num_glyphs() - 1);

            font.prime_glyph_cache(); // priming twice must not duplicate or grow
            assert_eq!(font.glyph_cache_snapshot().len(), snap.len());
        }

        #[test]
        fn decode_glyph_inner_seeds_the_bbox_from_the_advance() {
            let font = parse_mock();
            let gid_a = font.lookup_glyph_index('A' as u32).unwrap();
            let g = font.decode_glyph_inner(gid_a);
            assert_eq!(g.horz_advance, font.get_horizontal_advance(gid_a));
            assert!(!g.outline.is_empty(), "'A' has a glyf outline");
            assert!(g.bounding_box.max_x > g.bounding_box.min_x);
            assert!(g.bounding_box.max_y > g.bounding_box.min_y);
            assert!(g.raw_points.is_some() && g.raw_on_curve.is_some());
            assert_eq!(
                g.raw_points.as_ref().map(Vec::len),
                g.raw_on_curve.as_ref().map(Vec::len),
                "one on-curve flag per raw point"
            );

            // gid 0 (.notdef) decodes too, and the bbox stays inside i16
            let notdef = font.decode_glyph_inner(0);
            assert!(notdef.bounding_box.max_x >= notdef.bounding_box.min_x);
        }

        #[test]
        fn get_glyph_bbox_size_bounds() {
            let font = parse_mock();
            let gid_a = font.lookup_glyph_index('A' as u32).unwrap();
            let (w, h) = font.get_glyph_bbox_size(gid_a).expect("'A' has a bbox");
            assert!(w > 0 && h > 0);
            assert_eq!(w, i32::from(font.get_horizontal_advance(gid_a)));
            // out-of-range gid -> None (not a zero-sized box)
            assert!(font.get_glyph_bbox_size(u16::MAX).is_none());
            assert!(font.get_glyph_bbox_size(font.num_glyphs()).is_none());
        }

        #[test]
        fn get_vertical_metrics_without_vmtx_is_none() {
            let font = parse_mock();
            // Azul Mock Mono has neither vhea nor vmtx
            assert!(font.get_vertical_metrics(0).is_none());
            assert!(font.get_vertical_metrics(u16::MAX).is_none());

            // vhea present but a zero-length vmtx range must still bail out
            let mut synthetic = synthetic_font(4, None);
            synthetic.vhea_table = Some(plain_hhea());
            assert_eq!(synthetic.vmtx_range.1, 0);
            assert!(synthetic.get_vertical_metrics(0).is_none());
        }

        // ---------------------------------------------------------------
        // lazy loca/glyf: from_bytes_shared, eviction
        // ---------------------------------------------------------------

        #[test]
        fn from_bytes_shared_defers_loca_glyf_and_can_evict() {
            let font = mock_shared();
            assert!(matches!(font.loca_glyf, LocaGlyfState::Deferred { .. }));
            assert!(font.source_bytes_for_subset().is_some());

            // nothing is loaded until the first decode, so there is nothing to evict yet
            // (the space's stub comes from hmtx, not from loca+glyf)
            assert!(!font.evict_loca_glyf());

            // glyphs with outlines (the space's is pre-decoded: it loads nothing)
            let a = font.lookup_glyph_index('A' as u32).expect("A is mapped");
            let b = font.lookup_glyph_index('B' as u32).expect("B is mapped");
            let g1 = font.get_or_decode_glyph(a).expect("A must decode");
            assert!(
                font.evict_loca_glyf(),
                "a loaded Deferred slot is evictable"
            );
            assert!(!font.evict_loca_glyf(), "evicting twice is a no-op");

            // after eviction the face still decodes: it re-parses from the retained bytes
            let g2 = font
                .get_or_decode_glyph(b)
                .expect("B decodes after eviction");
            assert_eq!(g2.horz_advance, font.get_horizontal_advance(b));
            // and already-decoded glyphs still come from the glyph cache
            assert!(Arc::ptr_eq(&g1, &font.get_or_decode_glyph(a).unwrap()));
        }

        #[test]
        fn eager_faces_are_not_evictable() {
            let font = parse_mock();
            assert!(matches!(font.loca_glyf, LocaGlyfState::Loaded(Some(_))));
            let _ = font.get_or_decode_glyph(0);
            // Loaded faces have no retained source bytes to re-parse from
            assert!(!font.evict_loca_glyf());
            assert!(font.resolve_loca_glyf().is_some());
        }

        #[test]
        fn eager_and_deferred_paths_decode_identical_glyphs() {
            let eager = parse_mock();
            let lazy = mock_shared();
            assert_eq!(eager.num_glyphs(), lazy.num_glyphs());
            assert_eq!(eager.hash, lazy.hash); // same bytes + index -> same identity
            assert_eq!(eager, lazy); // PartialEq is hash-based

            let gid = eager.lookup_glyph_index('A' as u32).unwrap();
            assert_eq!(lazy.lookup_glyph_index('A' as u32), Some(gid));
            let a = eager.get_or_decode_glyph(gid).unwrap();
            let b = lazy.get_or_decode_glyph(gid).unwrap();
            assert_eq!(a.horz_advance, b.horz_advance);
            assert_eq!(a.outline.len(), b.outline.len());
            assert_eq!(a.bounding_box.min_x, b.bounding_box.min_x);
            assert_eq!(a.bounding_box.min_y, b.bounding_box.min_y);
            assert_eq!(a.bounding_box.max_x, b.bounding_box.max_x);
            assert_eq!(a.bounding_box.max_y, b.bounding_box.max_y);
        }

        /// `get_space_width` is the space glyph's `hmtx` advance, from every
        /// constructor: it was measured in `from_bytes_internal`, before the
        /// source bytes were attached, where every advance reads back 0 - so
        /// every real font's space was 0 wide (m4p's map labels lost their word
        /// gaps: "Im Wyl" became "ImWyl").
        #[test]
        fn the_space_width_is_the_space_glyphs_advance() {
            let eager = parse_mock();
            let space = eager.lookup_glyph_index(' ' as u32).expect("Mock Mono has a space");
            let advance = eager.get_horizontal_advance(space);
            assert!(advance > 0, "the space glyph advances the pen in hmtx");
            assert_eq!(eager.get_space_width(), Some(usize::from(advance)));

            let shared = mock_shared();
            assert_eq!(shared.get_space_width(), Some(usize::from(advance)));

            let attached = eager.with_source_bytes(Arc::new(rust_fontconfig::FontBytes::Owned(
                Arc::from(MOCK_MONO.to_vec()),
            )));
            assert_eq!(attached.get_space_width(), Some(usize::from(advance)));

            // the pre-decoded space glyph carries the same advance
            let glyph = shared.get_or_decode_glyph(space).expect("the space decodes");
            assert_eq!(glyph.horz_advance, advance);
        }

        /// A glyph of a CID-keyed CFF font (no `glyf`: Noto Sans CJK, Source Han
        /// Sans) decodes from the `CFF ` table with its outline and that
        /// outline's box, as a TrueType glyph does - from either constructor.
        /// printpdf's mock: gid 2 is "A", a rectangle 300 wide and 700 high.
        #[test]
        fn a_cid_keyed_cff_glyph_has_its_outlines_box() {
            const CFF_CID: &[u8] = include_bytes!("../assets/fonts/test/printpdf-mock-cff-cid.otf");
            let eager = ParsedFont::from_bytes(CFF_CID, 0, &mut Vec::new()).expect("parses");
            let shared = ParsedFont::from_bytes_shared(
                Arc::new(rust_fontconfig::FontBytes::Owned(Arc::from(CFF_CID.to_vec()))),
                0,
                &mut Vec::new(),
            )
            .expect("parses");
            for font in [eager, shared] {
                let a = font.lookup_glyph_index('A' as u32).expect("A is mapped");
                let glyph = font.get_or_decode_glyph(a).expect("A decodes");
                assert!(!glyph.outline.is_empty(), "A has its outline");
                let b = &glyph.bounding_box;
                assert_eq!((b.min_x, b.min_y, b.max_x, b.max_y), (0, 0, 300, 700));
                assert_eq!(glyph.horz_advance, 300);
            }
        }

        /// The OS/2 table's line metrics reach `pdf_font_metrics` and the full
        /// `FontMetrics` (`get_full_font_metrics` left them `None`, so an app
        /// that sets lines by `USE_TYPO_METRICS` read the table itself).
        #[test]
        fn the_os2_typographic_metrics_are_read() {
            use allsorts::{
                binary::read::ReadScope,
                font_data::FontData,
                tables::{os2::Os2, FontTableProvider},
                tag,
            };

            use crate::text3::default::FontRefExt;

            let font = parse_mock();
            let data = ReadScope::new(MOCK_MONO).read::<FontData<'_>>().unwrap();
            let provider = data.table_provider(0).unwrap();
            let os2_data = provider.table_data(tag::OS_2).unwrap().expect("Mock Mono has OS/2");
            let os2 = ReadScope::new(&os2_data).read_dep::<Os2>(os2_data.len()).unwrap();
            let v0 = os2.version0.as_ref().expect("a full OS/2 table");

            let m = font.pdf_font_metrics;
            assert_eq!(m.fs_selection, os2.fs_selection.bits());
            assert_eq!(m.use_typo_metrics(), os2.fs_selection.bits() & 0x80 != 0);
            assert_eq!(m.s_typo_ascender, Some(v0.s_typo_ascender));
            assert_eq!(m.s_typo_descender, Some(v0.s_typo_descender));
            assert_eq!(m.s_typo_line_gap, Some(v0.s_typo_line_gap));
            assert_eq!(m.us_win_ascent, Some(v0.us_win_ascent));
            assert_eq!(m.us_win_descent, Some(v0.us_win_descent));
            assert_eq!(m.sx_height, os2.version2to4.as_ref().map(|v| v.s_x_height));
            assert_eq!(m.s_cap_height, os2.version2to4.as_ref().map(|v| v.s_cap_height));
            assert_ne!(m.s_typo_ascender, Some(0), "a real ascender: {m:?}");

            let full = crate::parsed_font_to_font_ref(font).get_full_font_metrics();
            assert_eq!(full.fs_selection, m.fs_selection);
            assert_eq!(full.use_typo_metrics(), m.use_typo_metrics());
            assert_eq!(full.s_typo_ascender.as_option().copied(), m.s_typo_ascender);
            assert_eq!(full.s_typo_descender.as_option().copied(), m.s_typo_descender);
            assert_eq!(full.us_win_descent.as_option().copied(), m.us_win_descent);
            assert_eq!(full.s_cap_height.as_option().copied(), m.s_cap_height);

            // no OS/2 table: nothing
            assert_eq!(PdfFontMetrics::zero().s_typo_ascender, None);
            assert!(!PdfFontMetrics::zero().use_typo_metrics());
        }

        #[test]
        fn with_source_bytes_shares_the_arc() {
            let font = parse_mock();
            // from_bytes retains an owned copy, so subsetting works without an
            // explicit with_source_bytes call
            let auto = font
                .source_bytes_for_subset()
                .expect("from_bytes retains the source bytes");
            assert_eq!(auto.as_slice(), MOCK_MONO);

            let arc = Arc::new(rust_fontconfig::FontBytes::Owned(Arc::from(
                MOCK_MONO.to_vec(),
            )));
            let font = font.with_source_bytes(Arc::clone(&arc));
            let got = font.source_bytes_for_subset().unwrap();
            assert!(
                Arc::ptr_eq(&got, &arc),
                "attached bytes are shared, not copied"
            );
        }

        #[test]
        fn clone_shares_the_glyph_cache_and_drops_hinting() {
            let font = parse_mock();
            let g = font.get_or_decode_glyph(0).unwrap();
            let clone = font.clone();
            assert_eq!(clone, font);

            // the decode cache is Arc-shared, so the clone sees the decoded glyph...
            assert!(Arc::ptr_eq(&clone.get_or_decode_glyph(0).unwrap(), &g));
            // ...and decodes through the clone are visible from the original
            let _ = clone.get_or_decode_glyph(1);
            assert!(font.glyph_cache_snapshot().contains_key(&1));
            // HintInstance is not Clone: it is deliberately dropped
            assert!(clone.hint_instance().is_none());
        }

        #[test]
        fn gsub_and_gpos_are_memoised() {
            let font = parse_mock();
            assert!(
                font.gsub_bytes.is_some(),
                "Azul Mock Mono ships a GSUB table"
            );
            assert!(
                font.gpos_bytes.is_some(),
                "Azul Mock Mono ships a GPOS table"
            );

            match (font.gsub(), font.gsub()) {
                (Some(a), Some(b)) => assert!(Arc::ptr_eq(a, b), "gsub() must be memoised"),
                (None, None) => {}
                _ => panic!("gsub() must be deterministic across calls"),
            }
            match (font.gpos(), font.gpos()) {
                (Some(a), Some(b)) => assert!(Arc::ptr_eq(a, b), "gpos() must be memoised"),
                (None, None) => {}
                _ => panic!("gpos() must be deterministic across calls"),
            }
        }

        // ---------------------------------------------------------------
        // to_bytes / subset (round-trip)
        // ---------------------------------------------------------------

        #[test]
        fn to_bytes_round_trips_through_from_bytes() {
            let font = parse_mock();
            let rebuilt = font
                .to_bytes(None)
                .expect("from_bytes retains source bytes, so to_bytes must succeed");
            assert!(rebuilt.len() > 12);

            let mut warnings = Vec::new();
            let re = ParsedFont::from_bytes(&rebuilt, 0, &mut warnings)
                .expect("a font emitted by to_bytes must parse back");
            assert_eq!(re.num_glyphs(), font.num_glyphs());
            assert_eq!(re.font_metrics.units_per_em, font.font_metrics.units_per_em);
            assert_eq!(re.pdf_font_metrics.x_min, font.pdf_font_metrics.x_min);
            assert_eq!(re.pdf_font_metrics.y_max, font.pdf_font_metrics.y_max);

            let gid = font.lookup_glyph_index('A' as u32).unwrap();
            assert_eq!(
                re.lookup_glyph_index('A' as u32),
                Some(gid),
                "the cmap must survive the round-trip"
            );
            assert_eq!(
                re.get_horizontal_advance(gid),
                font.get_horizontal_advance(gid),
                "hmtx must survive the round-trip"
            );
        }

        #[test]
        fn to_bytes_with_an_absent_tag_errors_instead_of_panicking() {
            let font = parse_mock();
            // Azul Mock Mono has no CFF table: asking for it must surface an Err string
            assert!(font.to_bytes(Some(&[tag::CFF])).is_err());
            // an empty tag list still reads head+maxp internally: it must return, not panic
            drop(font.to_bytes(Some(&[])));
            // duplicate tags must not double-insert into the builder and blow up
            drop(font.to_bytes(Some(&[tag::HEAD, tag::HEAD, tag::MAXP])));
        }

        #[test]
        fn subset_maps_glyph_ids_and_produces_a_parseable_font() {
            let font = parse_mock();
            let gid_a = font.lookup_glyph_index('A' as u32).unwrap();
            let gid_b = font.lookup_glyph_index('B' as u32).unwrap();
            let (bytes, mapping) = font
                .subset(
                    &[(0, '\0'), (gid_a, 'A'), (gid_b, 'B')],
                    CmapTarget::Unrestricted,
                )
                .expect("subsetting a TrueType font must succeed");

            // the mapping is positional: original gid -> (index in the request, char)
            assert_eq!(mapping.len(), 3);
            assert_eq!(mapping.get(&0), Some(&(0, '\0')));
            assert_eq!(mapping.get(&gid_a), Some(&(1, 'A')));
            assert_eq!(mapping.get(&gid_b), Some(&(2, 'B')));

            let mut warnings = Vec::new();
            let sub =
                ParsedFont::from_bytes(&bytes, 0, &mut warnings).expect("the subset must re-parse");
            assert!(sub.num_glyphs() >= 3);
            assert!(sub.num_glyphs() <= font.num_glyphs());
            assert_eq!(
                sub.get_horizontal_advance(1),
                font.get_horizontal_advance(gid_a),
                "the remapped 'A' keeps its advance"
            );
        }

        #[test]
        fn subset_edge_inputs_do_not_panic() {
            let font = parse_mock();
            // an empty glyph list may be accepted or rejected; it must not panic
            if let Ok((_, mapping)) = font.subset(&[], CmapTarget::Unrestricted) {
                assert!(mapping.is_empty());
            }
            // an out-of-range gid must come back as a Result, never an OOB read
            drop(font.subset(&[(0, '\0'), (u16::MAX, 'x')], CmapTarget::Unrestricted));

            // duplicate gids collapse in the returned map: the later entry wins
            let gid_a = font.lookup_glyph_index('A' as u32).unwrap();
            if let Ok((_, mapping)) = font.subset(
                &[(0, '\0'), (gid_a, 'a'), (gid_a, 'b')],
                CmapTarget::Unrestricted,
            ) {
                assert_eq!(mapping.len(), 2);
                assert_eq!(mapping.get(&gid_a), Some(&(2, 'b')));
            }
        }

        // ---------------------------------------------------------------
        // empty / extreme instances (getters, predicates)
        // ---------------------------------------------------------------

        #[test]
        fn every_getter_survives_an_empty_font() {
            let font = synthetic_font(0, None);
            assert_eq!(font.num_glyphs(), 0);
            assert!(font.get_or_decode_glyph(0).is_none()); // 0 >= num_glyphs
            assert!(font.get_or_decode_glyph(u16::MAX).is_none());
            assert!(font.get_glyph_bbox_size(0).is_none());
            assert!(font.lookup_glyph_index('A' as u32).is_none()); // no cmap
            assert!(!font.has_glyph('A' as u32));
            assert!(!font.has_glyph(0));
            assert_eq!(font.get_horizontal_advance(0), 0);
            assert_eq!(font.get_horizontal_advance(u16::MAX), 0);
            assert_eq!(font.get_glyph_width_internal(0), Some(0));
            assert!(font.get_vertical_metrics(0).is_none());
            assert!(font.get_space_width().is_none());
            assert!(font.get_space_width_internal().is_none());
            assert!(font.glyph_cache_snapshot().is_empty());
            assert!(font.gsub().is_none() && font.gpos().is_none());
            assert!(font.resolve_loca_glyf().is_none());
            assert!(font.source_bytes_for_subset().is_none());
            assert_eq!(font.last_used_nanos(), 0);
            assert!(!font.evict_loca_glyf());
            assert!(font.hmtx_bytes().is_empty());
            assert!(font.vmtx_bytes().is_empty());
            assert!(font.get_hinted_advance_px(0, 16).is_none());
            font.for_each_decoded_glyph(|_, _| panic!("nothing has been decoded"));

            // without source bytes, the PDF paths must report an error, not panic
            assert!(font.to_bytes(None).is_err());
            assert!(font.subset(&[], CmapTarget::Unrestricted).is_err());
        }

        #[test]
        fn hmtx_bytes_without_source_bytes_is_empty_not_a_panic() {
            let mut font = synthetic_font(4, None);
            // ranges pointing into bytes we never retained must degrade to an empty
            // slice rather than unwrapping a None
            font.hmtx_range = (16, 32);
            font.vmtx_range = (48, 64);
            assert!(font.hmtx_bytes().is_empty());
            assert!(font.vmtx_bytes().is_empty());
            assert_eq!(font.get_horizontal_advance(0), 0);
        }

        #[test]
        fn hmtx_bytes_slices_the_retained_source() {
            let mut font = synthetic_font(2, None);
            let raw: Vec<u8> = (0u8..100).collect();
            font.original_bytes = Some(Arc::new(rust_fontconfig::FontBytes::Owned(Arc::from(raw))));
            font.hmtx_range = (10, 4);
            font.vmtx_range = (0, 0);
            assert_eq!(font.hmtx_bytes(), [10u8, 11, 12, 13].as_slice());
            assert!(font.vmtx_bytes().is_empty()); // a zero-length range short-circuits
        }

        #[test]
        fn mock_backed_font_overrides_advances_and_space_width() {
            let mock = MockFont::new(plain_metrics())
                .with_space_width(42)
                .with_glyph_advance(1, 500);
            let font = synthetic_font(4, Some(Box::new(mock)));

            assert_eq!(font.get_horizontal_advance(1), 500); // the mock wins over hmtx
            assert_eq!(font.get_horizontal_advance(3), 0); // unmapped gid -> 0, no panic
            assert_eq!(font.get_horizontal_advance(u16::MAX), 0);
            assert_eq!(font.get_space_width_internal(), Some(42));

            // the decoded record inherits the mock advance and, with no outline,
            // seeds its bbox from it
            let g = font.get_or_decode_glyph(1).expect("gid 1 < num_glyphs");
            assert_eq!(g.horz_advance, 500);
            assert_eq!(g.bounding_box.max_x, 500);
            assert!(g.outline.is_empty());
            assert_eq!(font.get_glyph_bbox_size(1), Some((500, 0)));
        }

        #[test]
        fn get_font_metrics_normalises_the_descent_sign() {
            let mut font = synthetic_font(1, None);

            font.font_metrics.descent = -200.0;
            assert_eq!(font.get_font_metrics().descent, 200.0);
            font.font_metrics.descent = 200.0;
            assert_eq!(font.get_font_metrics().descent, 200.0);

            // -0.0 is not > 0.0, so it takes the negation branch and comes out +0.0
            font.font_metrics.descent = -0.0;
            assert!(font.get_font_metrics().descent.is_sign_positive());

            font.font_metrics.descent = f32::NEG_INFINITY;
            assert_eq!(font.get_font_metrics().descent, f32::INFINITY);

            // NaN compares false against 0.0, so it is negated — and stays NaN
            font.font_metrics.descent = f32::NAN;
            assert!(font.get_font_metrics().descent.is_nan());

            // every other field passes through untouched
            font.font_metrics.descent = -10.0;
            font.font_metrics.ascent = f32::MAX;
            font.font_metrics.line_gap = -1.0;
            let m = font.get_font_metrics();
            assert_eq!(m.ascent, f32::MAX);
            assert_eq!(m.line_gap, -1.0);
            assert_eq!(m.units_per_em, font.font_metrics.units_per_em);
        }

        #[test]
        fn real_font_metrics_have_a_non_negative_descent() {
            let font = parse_mock();
            let m = font.get_font_metrics();
            assert!(m.descent >= 0.0, "get_font_metrics flips the descent sign");
            assert_eq!(m.descent, font.font_metrics.descent.abs());
            assert_eq!(m.ascent, font.font_metrics.ascent);
            assert_eq!(m.units_per_em, 1000);
        }

        // ---------------------------------------------------------------
        // reverse glyph cache
        // ---------------------------------------------------------------

        #[test]
        fn reverse_glyph_cache_round_trip_and_boundaries() {
            let mut font = synthetic_font(2, None);
            assert!(font.get_glyph_cluster_text(0).is_none());
            assert!(font.get_glyph_primary_char(0).is_none());

            font.cache_glyph_mapping(0, ""); // empty cluster
            font.cache_glyph_mapping(u16::MAX, "fi"); // ligature at the gid boundary
            font.cache_glyph_mapping(7, "\u{1F468}\u{200D}\u{1F469}"); // ZWJ cluster

            assert_eq!(font.get_glyph_cluster_text(0), Some(""));
            assert_eq!(font.get_glyph_primary_char(0), None); // no first char in ""
            assert_eq!(font.get_glyph_cluster_text(u16::MAX), Some("fi"));
            assert_eq!(font.get_glyph_primary_char(u16::MAX), Some('f'));
            assert_eq!(font.get_glyph_primary_char(7), Some('\u{1F468}'));
            assert!(font.get_glyph_cluster_text(1).is_none()); // never written

            font.cache_glyph_mapping(u16::MAX, "ffi"); // last write wins
            assert_eq!(font.get_glyph_cluster_text(u16::MAX), Some("ffi"));

            // clear_glyph_cache drops ONLY the reverse map, not the decoded outlines
            let decoded = font.get_or_decode_glyph(0).expect("gid 0 decodes");
            font.clear_glyph_cache();
            assert!(font.get_glyph_cluster_text(0).is_none());
            assert!(font.get_glyph_cluster_text(u16::MAX).is_none());
            assert!(font.get_glyph_primary_char(7).is_none());
            assert!(Arc::ptr_eq(
                font.glyph_cache_snapshot()
                    .get(&0)
                    .expect("outline cache is untouched"),
                &decoded
            ));
            font.clear_glyph_cache(); // idempotent
        }

        // ---------------------------------------------------------------
        // loading / cpurender
        // ---------------------------------------------------------------

        #[test]
        fn build_font_cache_does_not_panic() {
            // Smoke: the system font scan must complete. An empty cache is legitimate
            // (a headless image may ship no fonts), so only the call itself is asserted.
            let _cache = crate::font::loading::build_font_cache();
        }

        #[test]
        fn sans_serif_puts_helvetica_first_on_macos_and_nothing_else_moves() {
            use rust_fontconfig::{FcFallbackConfig, GenericFamily, OperatingSystem};

            use crate::font::loading::browser_generic_families;

            let crate_table = FcFallbackConfig::os_defaults(OperatingSystem::MacOS);
            let mut mac = crate_table.clone();
            browser_generic_families(&mut mac, OperatingSystem::MacOS);
            let sans = mac.generic_candidates(GenericFamily::SansSerif);
            assert_eq!(
                sans.first().map(String::as_str),
                Some("Helvetica"),
                "{sans:?}"
            );
            assert_eq!(
                sans.iter()
                    .filter(|f| f.eq_ignore_ascii_case("Helvetica"))
                    .count(),
                1,
                "Helvetica once: {sans:?}"
            );
            let rest: Vec<&String> = crate_table
                .generic_candidates(GenericFamily::SansSerif)
                .iter()
                .filter(|f| !f.eq_ignore_ascii_case("Helvetica"))
                .collect();
            assert_eq!(
                sans[1..].iter().collect::<Vec<_>>(),
                rest,
                "the rest keep their order"
            );
            for generic in [GenericFamily::Serif, GenericFamily::Monospace] {
                assert_eq!(
                    mac.generic_candidates(generic),
                    crate_table.generic_candidates(generic),
                    "{generic:?} does not move"
                );
            }

            // Elsewhere the platform's own generic families stay as they are,
            // but for `system-ui` (the OS UI font, see the next test); the
            // named families' metric twins are the test after it.
            for os in [OperatingSystem::Windows, OperatingSystem::Linux] {
                let mut config = FcFallbackConfig::os_defaults(os);
                browser_generic_families(&mut config, os);
                config.generic_families.remove(&GenericFamily::SystemUi);
                let mut table = FcFallbackConfig::os_defaults(os);
                table.generic_families.remove(&GenericFamily::SystemUi);
                assert_eq!(config.generic_families, table.generic_families, "{os:?}");
                assert_eq!(config.script_fallbacks, table.script_fallbacks, "{os:?}");
                assert_eq!(config.last_resort, table.last_resort, "{os:?}");
            }
        }

        /// A named family the machine lacks draws in its metric-compatible
        /// face, as in Chrome (fontconfig's metric aliases): Arial in
        /// Liberation Sans or Arimo, on every OS, after any substitute the
        /// system configured. Applying it twice changes nothing.
        #[test]
        fn a_missing_family_is_substituted_by_its_metric_compatible_twin() {
            use rust_fontconfig::{FcFallbackConfig, OperatingSystem};

            use crate::font::loading::browser_generic_families;

            for os in [OperatingSystem::MacOS, OperatingSystem::Windows, OperatingSystem::Linux] {
                let mut config = FcFallbackConfig::os_defaults(os);
                browser_generic_families(&mut config, os);
                assert_eq!(
                    config.substitutions_for("Arial"),
                    ["Liberation Sans", "Arimo", "Albany AMT"],
                    "{os:?}"
                );
                assert_eq!(
                    &config.substitutions_for("times new roman")[..2],
                    ["Liberation Serif", "Tinos"],
                    "{os:?}: the lookup ignores case"
                );
                assert_eq!(
                    &config.substitutions_for("Courier New")[..2],
                    ["Liberation Mono", "Cousine"],
                    "{os:?}"
                );
                let once = config.clone();
                browser_generic_families(&mut config, os);
                assert_eq!(config, once, "{os:?}: idempotent");
            }

            let mut configured = FcFallbackConfig::empty();
            configured.substitutions.insert(
                rust_fontconfig::utils::normalize_family_name("Arial"),
                vec!["Arimo".to_string()],
            );
            browser_generic_families(&mut configured, OperatingSystem::Linux);
            assert_eq!(
                configured.substitutions_for("Arial"),
                ["Arimo", "Liberation Sans", "Albany AMT"],
                "the system's substitute stays first"
            );
            assert_eq!(
                configured.expand_family("Arial", &[]),
                ["Arial", "Arimo", "Liberation Sans", "Albany AMT"],
                "the family itself comes first: an installed Arial draws"
            );
        }

        /// `system-ui` is the font the OS draws its own UI in, the ONE list
        /// azul's `system:ui` role draws with too (`SystemFontType::Ui`'s
        /// chain, css/src/system.rs): San Francisco ("System Font") on
        /// macOS, Segoe UI Variable on Windows (the Windows 11 Settings
        /// font; Chrome's system-ui is the older message font "Segoe UI"),
        /// on Linux the desktop's fontconfig `system-ui` alias when it has
        /// one, then the usual desktop UI faces (SYSUI8).
        #[test]
        fn system_ui_is_the_os_ui_font_on_every_platform() {
            use rust_fontconfig::{FcFallbackConfig, GenericFamily, OperatingSystem};

            use crate::font::loading::browser_generic_families;

            let first = |os: OperatingSystem, config: &mut FcFallbackConfig| {
                browser_generic_families(config, os);
                config
                    .generic_candidates(GenericFamily::SystemUi)
                    .first()
                    .cloned()
            };
            for (os, expected) in [
                (OperatingSystem::MacOS, "System Font"),
                (OperatingSystem::IOS, "System Font"),
                (OperatingSystem::Windows, "Segoe UI Variable Text"),
                (OperatingSystem::Linux, "Cantarell"),
                (OperatingSystem::Android, "Roboto"),
            ] {
                let mut config = FcFallbackConfig::os_defaults(os);
                assert_eq!(first(os, &mut config).as_deref(), Some(expected), "{os:?}");
            }

            // A desktop whose fontconfig names a `system-ui` keeps it first.
            let mut linux = FcFallbackConfig::os_defaults(OperatingSystem::Linux);
            linux
                .generic_families
                .insert(GenericFamily::SystemUi, vec![String::from("Inter")]);
            assert_eq!(
                first(OperatingSystem::Linux, &mut linux).as_deref(),
                Some("Inter")
            );
            let list = linux.generic_candidates(GenericFamily::SystemUi);
            assert!(
                list.iter().any(|f| f == "Cantarell"),
                "the desktop faces follow it: {list:?}"
            );

            // Idempotent: a second pass changes nothing.
            let mut once = FcFallbackConfig::os_defaults(OperatingSystem::MacOS);
            browser_generic_families(&mut once, OperatingSystem::MacOS);
            let mut twice = once.clone();
            browser_generic_families(&mut twice, OperatingSystem::MacOS);
            assert_eq!(once, twice);
        }

        /// The desktop's own UI font (azul's detected
        /// `SystemStyle::fonts.ui_font`: GNOME's or KDE's font setting) goes
        /// first in `system-ui`, once, and the rest keep their order.
        #[test]
        fn the_desktops_ui_font_goes_first_in_system_ui() {
            use rust_fontconfig::{FcFallbackConfig, GenericFamily, OperatingSystem};

            use crate::font::loading::{browser_generic_families, prefer_system_ui_font};

            let mut config = FcFallbackConfig::os_defaults(OperatingSystem::Linux);
            browser_generic_families(&mut config, OperatingSystem::Linux);
            let before = config.generic_candidates(GenericFamily::SystemUi).to_vec();
            prefer_system_ui_font(&mut config, "Noto Sans");
            let after = config.generic_candidates(GenericFamily::SystemUi).to_vec();
            assert_eq!(after.first().map(String::as_str), Some("Noto Sans"));
            assert_eq!(
                after.iter().filter(|f| f.as_str() == "Noto Sans").count(),
                1,
                "once: {after:?}"
            );
            let rest: Vec<&String> = before
                .iter()
                .filter(|f| f.as_str() != "Noto Sans")
                .collect();
            assert_eq!(after[1..].iter().collect::<Vec<_>>(), rest);

            // Blank names change nothing.
            let mut blank = config.clone();
            prefer_system_ui_font(&mut blank, "  ");
            assert_eq!(blank, config);
        }

        #[cfg(feature = "cpurender")]
        #[test]
        fn build_glyph_path_needs_at_least_one_operation() {
            let empty = OwnedGlyph {
                bounding_box: OwnedGlyphBoundingBox {
                    max_x: 0,
                    max_y: 0,
                    min_x: 0,
                    min_y: 0,
                },
                horz_advance: 500,
                outline: Vec::new(),
                phantom_points: None,
                raw_points: None,
                raw_on_curve: None,
                raw_contour_ends: None,
                instructions: None,
            };
            // a space-like glyph has no ops -> None (the caller must skip it)
            assert!(build_glyph_path(&empty).is_none());
            // an outline whose only contour is empty is still "no ops"
            let hollow = OwnedGlyph {
                outline: vec![GlyphOutline {
                    operations: Vec::<GlyphOutlineOperation>::new().into(),
                }],
                ..empty.clone()
            };
            assert!(build_glyph_path(&hollow).is_none());

            // every op kind, at the i16 extremes, must survive the f64 conversion
            let full = OwnedGlyph {
                outline: vec![GlyphOutline {
                    operations: vec![
                        GlyphOutlineOperation::MoveTo(OutlineMoveTo {
                            x: i16::MIN,
                            y: i16::MAX,
                        }),
                        GlyphOutlineOperation::LineTo(OutlineLineTo {
                            x: i16::MAX,
                            y: i16::MIN,
                        }),
                        GlyphOutlineOperation::QuadraticCurveTo(OutlineQuadTo {
                            ctrl_1_x: 0,
                            ctrl_1_y: 0,
                            end_x: 1,
                            end_y: 1,
                        }),
                        GlyphOutlineOperation::CubicCurveTo(OutlineCubicTo {
                            ctrl_1_x: 0,
                            ctrl_1_y: 0,
                            ctrl_2_x: 0,
                            ctrl_2_y: 0,
                            end_x: 2,
                            end_y: 2,
                        }),
                        GlyphOutlineOperation::ClosePath,
                    ]
                    .into(),
                }],
                ..empty
            };
            assert!(build_glyph_path(&full).is_some());
        }

        // ---------------------------------------------------------------
        // the browsers' Times / Helvetica / Courier ascent adjustment
        // ---------------------------------------------------------------

        /// Apple's Helvetica (hhea 1577 / -471 / 0 at 2048 upem) has a
        /// `line-height: normal` of exactly 1em. Chrome and Safari on Apple
        /// platforms grow the rounded ascent of EXACTLY the families Times,
        /// Helvetica and Courier (Blink `FontMetrics::AscentDescentWithHacks`
        /// compares `FontFamilyName()`, WebKit `SimpleFontData::platformInit`)
        /// so that they line up with the Microsoft fonts the web was made
        /// with: a 16px Helvetica line is 18px in Chrome. Matched by the name
        /// table's FAMILY (every Apple face of the three says exactly that,
        /// Helvetica Light included); other platforms' Chrome does not boost.
        #[test]
        fn exactly_times_helvetica_and_courier_get_the_browsers_ascent_boost_on_apple_platforms() {
            let apple = cfg!(any(target_os = "macos", target_os = "ios"));
            for family in ["Times", "Helvetica", "Courier"] {
                assert_eq!(
                    browser_ascent_boost(Some(family)),
                    apple,
                    "{family} is boosted exactly where Chrome boosts it (Apple platforms)"
                );
            }
            // Other families keep their metrics - Helvetica Neue, Times New
            // Roman and Courier New included, and PostScript names are not
            // family names.
            for family in [
                "Helvetica Neue",
                "Times New Roman",
                "Courier New",
                "Arial",
                "Nimbus Sans",
                "helvetica",
                "Helvetica-Bold",
                "Times-Roman",
            ] {
                assert!(
                    !browser_ascent_boost(Some(family)),
                    "{family} is not boosted"
                );
            }
            assert!(!browser_ascent_boost(None));
        }

        /// The boost reaches the metrics a parsed face lays text out with:
        /// Apple's Helvetica, where the machine has it (macOS), keeps its own
        /// hhea ascent and carries the flag, and its 16px / 22px `normal`
        /// lines are Chrome's 18px / 25px (12 + 2 + 4 + 0 and 17 + 3 + 5 + 0).
        /// Helvetica Neue does not carry it. Elsewhere there is no such face
        /// to parse, and the test has nothing to check.
        #[test]
        fn apples_helvetica_parses_with_the_browsers_ascent_boost() {
            let Ok(bytes) = std::fs::read("/System/Library/Fonts/Helvetica.ttc") else {
                return;
            };
            let mut warnings = Vec::new();
            let font = ParsedFont::from_bytes(&bytes, 0, &mut warnings)
                .expect("the system Helvetica parses");
            let m = font.font_metrics;
            assert!(m.browser_ascent_boost, "Apple's Helvetica is boosted");
            assert!(
                (m.ascent - 1577.0).abs() < 0.01,
                "the font-unit ascent stays the hhea one: {}",
                m.ascent
            );
            for (size, chrome) in [(16.0, 18.0), (22.0, 25.0)] {
                let got = crate::text3::cache::LineHeight::Normal.resolve_with_metrics(size, &m);
                assert!(
                    (got - chrome).abs() < 0.01,
                    "Helvetica {size}px: Chrome {chrome}px, azul {got}px"
                );
            }
            if let Ok(neue) = std::fs::read("/System/Library/Fonts/HelveticaNeue.ttc") {
                let font = ParsedFont::from_bytes(&neue, 0, &mut warnings)
                    .expect("the system Helvetica Neue parses");
                assert!(
                    !font.font_metrics.browser_ascent_boost,
                    "Helvetica Neue is another family"
                );
            }
        }

        /// A parsed face carries its OS/2 x-height and cap height (version 2+:
        /// `sxHeight`, `sCapHeight`), which the strut's `vertical-align:
        /// middle` and `text-box-edge: ex / cap` read; they were always
        /// `None`, so every face fell back to 0.5em / 0.7em (MAILENG6 item 6).
        /// Arial: 1062 and 1467 at 2048 upem, where the machine has it.
        #[test]
        fn a_parsed_face_carries_its_os2_x_height_and_cap_height() {
            let Ok(bytes) = std::fs::read("/System/Library/Fonts/Supplemental/Arial.ttf") else {
                return;
            };
            let mut warnings = Vec::new();
            let m = ParsedFont::from_bytes(&bytes, 0, &mut warnings)
                .expect("the system Arial parses")
                .font_metrics;
            assert_eq!(m.x_height, Some(1062.0), "Arial's OS/2 sxHeight");
            assert_eq!(m.cap_height, Some(1467.0), "Arial's OS/2 sCapHeight");
        }

        // ---------------------------------------------------------------
        // Tracking (the AAT `trak` table, SYSUI8)
        // ---------------------------------------------------------------

        /// A `trak` table built by hand (Apple's TrueType Reference layout,
        /// offsets from the table's start): sizes 10 and 20, three tracks;
        /// only the normal one (track 0: +10 at 10pt, -10 at 20pt) is read.
        #[test]
        fn tracking_reads_the_normal_track_and_interpolates_between_sizes() {
            let mut t: Vec<u8> = Vec::new();
            // header: version 1.0, format 0, horizOffset 12, vertOffset 0, reserved
            t.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 12, 0, 0, 0, 0]);
            // track data: nTracks 3, nSizes 2, sizeTableOffset 44
            t.extend_from_slice(&[0, 3, 0, 2, 0, 0, 0, 44]);
            // tracks: (-1.0, name 256, values at 52), (0.0, 257, 56), (1.0, 258, 60)
            t.extend_from_slice(&[0xFF, 0xFF, 0, 0, 1, 0, 0, 52]);
            t.extend_from_slice(&[0, 0, 0, 0, 1, 1, 0, 56]);
            t.extend_from_slice(&[0, 1, 0, 0, 1, 2, 0, 60]);
            // size table: 10.0, 20.0 (16.16)
            t.extend_from_slice(&[0, 10, 0, 0, 0, 20, 0, 0]);
            // values: track -1 (-30, -40), track 0 (+10, -10), track 1 (50, 60)
            t.extend_from_slice(&(-30i16).to_be_bytes());
            t.extend_from_slice(&(-40i16).to_be_bytes());
            t.extend_from_slice(&10i16.to_be_bytes());
            t.extend_from_slice(&(-10i16).to_be_bytes());
            t.extend_from_slice(&50i16.to_be_bytes());
            t.extend_from_slice(&60i16.to_be_bytes());

            let tracking = Tracking::parse(&t).expect("the table parses");
            assert_eq!(tracking.sizes, vec![(10.0, 10), (20.0, -10)]);
            assert_eq!(tracking.at(10.0), 10.0);
            assert_eq!(tracking.at(15.0), 0.0, "halfway between the two sizes");
            assert_eq!(tracking.at(20.0), -10.0);
            assert_eq!(tracking.at(4.0), 10.0, "below the table: its first value");
            assert_eq!(tracking.at(200.0), -10.0, "above the table: its last value");
            assert_eq!(tracking.at(f32::NAN), 10.0);

            // No horizontal data, a truncated table, no table at all.
            let mut vertical_only = t.clone();
            vertical_only[6] = 0;
            vertical_only[7] = 0;
            assert_eq!(Tracking::parse(&vertical_only), None);
            assert_eq!(Tracking::parse(&t[..30]), None);
            assert_eq!(Tracking::parse(&[]), None);
        }

        /// San Francisco (`SFNS.ttf`) tracks its glyphs by the values
        /// CoreText applies: -40 units at 16px, -50 at 18 (between 17's -52
        /// and 20's -46), +28 at 28. Helvetica has no `trak` table.
        #[test]
        fn the_system_font_carries_coretexts_tracking() {
            let Ok(sf) = std::fs::read("/System/Library/Fonts/SFNS.ttf") else {
                return;
            };
            let mut warnings = Vec::new();
            let font = ParsedFont::from_bytes(&sf, 0, &mut warnings).expect("SFNS.ttf parses");
            let tracking = font.tracking.as_ref().expect("SF has a trak table");
            assert_eq!(tracking.at(16.0), -40.0);
            assert_eq!(tracking.at(18.0), -50.0);
            assert_eq!(tracking.at(28.0), 28.0);
            if let Ok(helvetica) = std::fs::read("/System/Library/Fonts/Helvetica.ttc") {
                let font =
                    ParsedFont::from_bytes(&helvetica, 0, &mut warnings).expect("Helvetica parses");
                assert!(font.tracking.is_none(), "Helvetica is not tracked");
            }
        }
    }

    #[cfg(all(test, not(feature = "web_lift")))]
    mod audit_a8_tests {
        use std::cell::Cell;

        use super::*;

        thread_local! {
            /// `ParsedFont::build_hint_instance` calls on this thread.
            pub(super) static HINT_BUILDS: Cell<usize> = const { Cell::new(0) };
        }

        fn hint_builds() -> usize {
            HINT_BUILDS.with(Cell::get)
        }

        const MOCK_MONO: &[u8] = crate::text3::mock_fonts::MOCK_MONO_TTF;

        fn shared(bytes: &[u8]) -> Option<ParsedFont> {
            let arc = Arc::new(rust_fontconfig::FontBytes::Owned(Arc::from(bytes.to_vec())));
            ParsedFont::from_bytes_shared(arc, 0, &mut Vec::new())
        }

        /// What the load built before A8-24: `HintInstance::new` over the
        /// provider `from_bytes_internal` hands an OpenType face's `from_provider`.
        fn eager_reference(bytes: &[u8]) -> Option<allsorts::hinting::HintInstance> {
            let provider = ManualTableProvider::new(bytes, 0)?;
            allsorts::hinting::HintInstance::new(&provider).ok().flatten()
        }

        /// Hints `ch` at `ppem` with `hint`, as `build_hinted_path` scales it.
        fn hint_char(
            font: &ParsedFont,
            hint: &mut allsorts::hinting::HintInstance,
            ch: char,
            ppem: u16,
        ) -> Option<Vec<(i32, i32)>> {
            use allsorts::hinting::f26dot6::{compute_scale, F26Dot6};
            let glyph = font.get_or_decode_glyph(font.lookup_glyph_index(u32::from(ch))?)?;
            let scale = compute_scale(ppem, font.font_metrics.units_per_em);
            let points: Vec<(i32, i32)> = glyph
                .raw_points
                .as_ref()?
                .iter()
                .map(|&(x, y)| {
                    (
                        F26Dot6::from_funits(i32::from(x), scale).to_bits(),
                        F26Dot6::from_funits(i32::from(y), scale).to_bits(),
                    )
                })
                .collect();
            let advance = F26Dot6::from_funits(i32::from(glyph.horz_advance), scale).to_bits();
            hint.set_ppem(ppem, f64::from(ppem)).ok()?;
            hint.hint_glyph(
                &points,
                glyph.raw_on_curve.as_ref()?,
                glyph.raw_contour_ends.as_ref()?,
                glyph.instructions.as_deref().unwrap_or(&[]),
                advance,
            )
            .ok()
        }

        #[test]
        fn a_load_builds_no_hint_instance_and_its_first_use_builds_one() {
            let before = hint_builds();
            let font = shared(MOCK_MONO).expect("Azul Mock Mono parses");
            let eager = ParsedFont::from_bytes(MOCK_MONO, 0, &mut Vec::new()).expect("parses");
            assert_eq!(hint_builds(), before, "a load runs no HintInstance::new");
            assert!(font.hint_slot.get().is_none(), "the slot is still unbuilt");
            // Mock Mono has a version-1 maxp and no fpgm: the eager build made one.
            assert!(eager_reference(MOCK_MONO).is_some());
            assert!(font.hint_instance().is_some());
            assert!(font.hint_instance().is_some());
            assert!(eager.hint_instance().is_some());
            assert_eq!(hint_builds(), before + 2, "one build per face, on its first use");
            // a clone dropped hinting before, and builds none now
            let clone = font.clone();
            assert!(clone.hint_instance().is_none());
            assert_eq!(hint_builds(), before + 2);
            // a face without source bytes has nothing to build from
            let bare = ParsedFont::from_bytes_internal(MOCK_MONO, 0, &mut Vec::new(), true)
                .expect("parses");
            assert!(bare.hint_instance().is_none());
        }

        #[test]
        fn the_instance_built_on_first_use_hints_as_the_eager_one_did() {
            // Mock Mono (no fpgm) everywhere, plus one face with real fpgm/prep
            // programs where the platform has it.
            let candidates = [
                "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "C:/Windows/Fonts/arial.ttf",
            ];
            let mut faces = vec![MOCK_MONO.to_vec()];
            faces.extend(candidates.iter().find_map(|p| std::fs::read(p).ok()));
            for bytes in &faces {
                let font = shared(bytes).expect("parses");
                let Some(mut reference) = eager_reference(bytes) else {
                    assert!(font.hint_instance().is_none(), "no instance before, none now");
                    continue;
                };
                let mut lazy = font.hint_instance().expect("built on first use").lock().unwrap();
                for ppem in [11, 16, 23] {
                    for ch in ['a', 'g', 'H', '0'] {
                        assert_eq!(
                            hint_char(&font, &mut lazy, ch, ppem),
                            hint_char(&font, &mut reference, ch, ppem),
                            "{ch:?} at {ppem} ppem"
                        );
                    }
                }
            }
        }

        #[test]
        fn a_hinted_advance_is_the_rounded_scaled_hmtx_advance_of_every_glyph() {
            // A8-25 dropped the per-glyph points Vec the function built and never
            // read; what it returns is unchanged: Some(round(scaled hmtx)) for every
            // glyph that decodes, with the interpreter set to the ppem.
            use allsorts::hinting::f26dot6::{compute_scale, F26Dot6};
            let font = shared(MOCK_MONO).expect("parses");
            for ppem in [9u16, 16, 31] {
                let scale = compute_scale(ppem, font.font_metrics.units_per_em);
                for gid in 0..font.num_glyphs() {
                    let expected = font.get_or_decode_glyph(gid).map(|_| {
                        let adv = F26Dot6::from_funits(
                            i32::from(font.get_horizontal_advance(gid)),
                            scale,
                        );
                        ((adv.to_bits() + 32) & !63) as f32 / 64.0
                    });
                    assert_eq!(font.get_hinted_advance_px(gid, ppem), expected, "gid {gid}");
                }
            }
        }

        /// A8-37: a face keeps its GSUB and GPOS as ranges of its source bytes,
        /// not as copies, and they are the very bytes the table provider hands
        /// out; the layout tables parsed from them answer as the ones parsed
        /// from a copy do (a system face with real features where there is one).
        /// Mutation: `TableBytes::Owned(table.into_owned())` for every table
        /// fails the `InSource` assertions.
        #[test]
        fn layout_tables_are_kept_as_ranges_of_the_source() {
            use allsorts::{
                binary::read::ReadScope,
                layout::{new_layout_cache, LayoutTable, GSUB},
                tables::FontTableProvider,
                tag,
            };
            let candidates = [
                "/System/Library/Fonts/Supplemental/Times New Roman.ttf",
                "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                "C:/Windows/Fonts/arial.ttf",
            ];
            let mut faces = vec![MOCK_MONO.to_vec()];
            faces.extend(candidates.iter().find_map(|p| std::fs::read(p).ok()));
            for bytes in &faces {
                let font = shared(bytes).expect("parses");
                let provider = ManualTableProvider::new(bytes, 0).expect("an sfnt");
                for (kept, table) in [(&font.gsub_bytes, tag::GSUB), (&font.gpos_bytes, tag::GPOS)] {
                    let Some(expected) = provider.table_data(table).ok().flatten() else {
                        assert!(kept.is_none());
                        continue;
                    };
                    let kept = kept.as_ref().expect("the table is kept");
                    assert!(matches!(kept, TableBytes::InSource { .. }), "{kept:?}");
                    assert_eq!(font.table_bytes(kept), Some(&expected[..]));
                }
                let Some(copy) = provider.table_data(tag::GSUB).ok().flatten() else {
                    continue;
                };
                let from_copy = ReadScope::new(&copy)
                    .read::<LayoutTable<GSUB>>()
                    .ok()
                    .map(new_layout_cache);
                assert_eq!(font.gsub().is_some(), from_copy.is_some());
                let Some(from_copy) = from_copy else {
                    continue;
                };
                for script in [tag::LATN, tag::DFLT, tag::ARAB] {
                    for feature in [tag::LIGA, tag::KERN, tag::SMCP, tag::CCMP, tag::LOCL] {
                        let table = &from_copy.layout_table;
                        let reference = table
                            .find_script_or_default(script)
                            .ok()
                            .flatten()
                            .and_then(|s| s.find_langsys_or_default(None).ok().flatten())
                            .is_some_and(|langsys| {
                                matches!(table.find_langsys_feature(langsys, feature, None), Ok(Some(_)))
                            });
                        assert_eq!(font.has_gsub_feature_tag(script, feature), reference);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "font_identity_test.rs"]
mod font_identity_test;
