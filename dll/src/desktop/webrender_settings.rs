//! Environment-configured settings for the WebRender compositor and texture cache.
//!
//! Parsed once at startup via [`WebRenderSettings::from_lookup`] using `&dyn EnvSource`
//! without reading process globals directly. [`WebRenderSettings::default`] reflects an
//! empty environment (opt-out switches enabled, numeric budgets at defaults).

use azul_core::window::DebugState;
use azul_css::env::EnvSource;

/// `AZ_WR_HIT_TEST=1`: hand the hit-test areas of a display list to WebRender.
const HIT_TEST_ITEMS: &str = "AZ_WR_HIT_TEST";
/// `AZ_WR_VIEW_SLICE=0`: no scroll frame of its own under a view's content.
const VIEW_SLICE: &str = "AZ_WR_VIEW_SLICE";
/// `AZ_WR_ZOOM_TILES=0`: no zoom frame (picture cache slice) for a view's zoom.
const ZOOM_TILES: &str = "AZ_WR_ZOOM_TILES";
/// `AZ_WR_ATLAS_SIZE`: the size of the large texture atlases.
const ATLAS_SIZE: &str = "AZ_WR_ATLAS_SIZE";
/// `AZ_WR_IMAGE_BUDGET_MB`: how much of the images WebRender's texture cache keeps.
const IMAGE_BUDGET_MB: &str = "AZ_WR_IMAGE_BUDGET_MB";
/// `AZ_WR_GLYPH_BUDGET_MB`: how much of the glyphs WebRender's texture cache keeps.
const GLYPH_BUDGET_MB: &str = "AZ_WR_GLYPH_BUDGET_MB";
/// `AZ_WALK_GPU_VALUES`: walk and hash the bound GPU values on every frame.
const WALK_GPU_VALUES: &str = "AZ_WALK_GPU_VALUES";
/// `AZ_WR_SYNC_SCENE`: synchronize the WebRender scene on every frame.
const SYNC_SCENE: &str = "AZ_WR_SYNC_SCENE";
/// `AZ_WR_HIT_TESTER`: create WebRender's hit tester at window creation (macOS).
const HIT_TESTER: &str = "AZ_WR_HIT_TESTER";

/// The atlas size when the environment names none.
const DEFAULT_ATLAS_SIZE: i32 = 1024;
/// The smallest atlas size the variable can ask for.
const MIN_ATLAS_SIZE: i32 = 512;
/// The largest atlas size the variable can ask for.
const MAX_ATLAS_SIZE: i32 = 4096;
/// The image budget when the environment names none, in megabytes.
const DEFAULT_IMAGE_BUDGET_MB: usize = 256;
/// The glyph budget when the environment names none, in megabytes.
const DEFAULT_GLYPH_BUDGET_MB: usize = 16;
/// No budget is larger than this many megabytes, whatever the variable says.
const MAX_BUDGET_MB: usize = 1024;

/// The settings of the WebRender path.
// Each flag is its own switch of a debugging session: a set of enums would only rename them.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebRenderSettings {
    /// `AZ_WR_HIT_TEST=1`: translates display-list hit-test areas for WebRender (off by default).
    pub hit_test_items: bool,
    /// A view's content is put under an explicit scroll frame of its own. On unless
    /// `AZ_WR_VIEW_SLICE=0`.
    pub view_slice: bool,
    /// A view's zoom is put above a picture cache slice of its own. On unless
    /// `AZ_WR_ZOOM_TILES=0`.
    pub zoom_tiles: bool,
    /// `AZ_WR_ATLAS_SIZE` clamped to 512..=4096: the size of the large texture atlases (1024 when
    /// the variable is unset or not a number).
    pub atlas_size: i32,
    /// `AZ_WR_IMAGE_BUDGET_MB` (at most 1024): megabytes of images the texture cache keeps; 256
    /// when the variable is unset or not a number, `0` gives WebRender's own rule.
    pub image_budget_mb: usize,
    /// `AZ_WR_GLYPH_BUDGET_MB` (at most 1024): megabytes of glyphs the texture cache keeps; 16
    /// when the variable is unset or not a number, `0` gives WebRender's own rule.
    pub glyph_budget_mb: usize,
    /// `AZ_WALK_GPU_VALUES` is set, not empty and not `0`: the GPU values are walked and hashed on
    /// every frame.
    pub walk_gpu_values: bool,
    /// `AZ_WR_SYNC_SCENE` is set (non-empty and not `0`): synchronize the scene on every frame.
    pub sync_scene: bool,
    /// `AZ_WR_HIT_TESTER` is set (to anything): WebRender's hit tester is created with the window.
    pub hit_tester: bool,
    /// `AZ_OVERLAY`: what is drawn over every window, beside what the window itself asks for.
    pub overlay: DebugState,
}

/// A switch that is on when the variable is set to something that is not empty and not `0`.
fn flag(env: &dyn EnvSource, name: &str) -> bool {
    env.var(name).is_some_and(|v| !v.is_empty() && v != "0")
}

/// A switch that is on unless the variable is `0`.
fn on_unless_zero(env: &dyn EnvSource, name: &str) -> bool {
    !env.var(name).is_some_and(|v| v == "0")
}

/// A number of megabytes: the variable's, or `default`, at most [`MAX_BUDGET_MB`].
fn megabytes(env: &dyn EnvSource, name: &str, default: usize) -> usize {
    env.var(name)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(default)
        .min(MAX_BUDGET_MB)
}

impl WebRenderSettings {
    /// The settings of this process, read once. The translation of a display list runs far below a window and has no settings at
    /// hand; it asks here instead of reading single variables with rules of its own.
    pub(crate) fn of_the_process() -> &'static Self {
        static SETTINGS: std::sync::OnceLock<WebRenderSettings> = std::sync::OnceLock::new();
        SETTINGS.get_or_init(|| Self::from_lookup(&crate::env::ProcessEnv::new()))
    }

    /// Parses settings from `env` (an empty environment uses all defaults).
    #[must_use]
    pub fn from_lookup(env: &dyn EnvSource) -> Self {
        Self {
            hit_test_items: env.var(HIT_TEST_ITEMS).is_some_and(|v| v == "1"),
            view_slice: on_unless_zero(env, VIEW_SLICE),
            zoom_tiles: on_unless_zero(env, ZOOM_TILES),
            atlas_size: env
                .var(ATLAS_SIZE)
                .and_then(|s| s.parse::<i32>().ok())
                .map_or(DEFAULT_ATLAS_SIZE, |v| {
                    v.clamp(MIN_ATLAS_SIZE, MAX_ATLAS_SIZE)
                }),
            image_budget_mb: megabytes(env, IMAGE_BUDGET_MB, DEFAULT_IMAGE_BUDGET_MB),
            glyph_budget_mb: megabytes(env, GLYPH_BUDGET_MB, DEFAULT_GLYPH_BUDGET_MB),
            walk_gpu_values: flag(env, WALK_GPU_VALUES),
            sync_scene: flag(env, SYNC_SCENE),
            hit_tester: env.is_set(HIT_TESTER),
            overlay: DebugState::from_lookup(env),
        }
    }
}

impl Default for WebRenderSettings {
    /// The empty environment's.
    fn default() -> Self {
        Self::from_lookup(&azul_css::env::NoEnv)
    }
}

#[cfg(test)]
#[path = "webrender_settings_test.rs"]
mod tests;
