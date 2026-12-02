//! Unified `map` widget helper (see [`crate::unified`]), isolating desktop `map-tiles` worker wiring from WASM/stub targets.

#[cfg(az_desktop)]
pub use crate::desktop::extra::map::*;

/// wasm fallback: no tile-fetch worker, so render the placeholder DOM directly
/// (identical to the desktop `map-tiles`-off path).
#[cfg(any(target_arch = "wasm32", az_engine_stubs))]
pub fn map_widget_dom(widget: azul_layout::widgets::map::MapWidget) -> azul_core::dom::Dom {
    widget.dom()
}
