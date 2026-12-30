//! Web backend's [`HeadlessApp`] state, holding the initial render snapshot, config, font cache,
//! and resolved layout callback metadata serialized into HTML for wasm hydration.

use std::sync::Arc;

use azul_core::{
    callbacks::LayoutCallback, refany::RefAny, resources::AppConfig, styled_dom::StyledDom,
};
use azul_layout::window_state::FullWindowState;
use rust_fontconfig::FcFontCache;

/// Browser-side app state constructed in [`crate::web::run_web`] after initial layout and
/// embedded in rendered HTML via [`headless_app_to_json`](super::hydration::headless_app_to_json).
pub struct HeadlessApp {
    /// User's root RefAny -- the App's data model.
    pub app_data: RefAny,
    /// App-level config (font_loading, accessibility, etc.).
    pub config: AppConfig,
    /// FcFontCache: same layout as desktop, but the JSON serializer
    /// rewrites `path` fields to `/az/font/<id>` URLs for the wasm
    /// side.
    pub font_cache: Arc<FcFontCache>,
    /// Initial window state used by the wasm client for event dispatch and state-mutation baselines.
    pub window_state: FullWindowState,
    /// Most recent layout output. Hit-tested against incoming events
    /// + reconciled against on RefreshDom (M8.5c/d).
    pub current_dom: StyledDom,
    /// The root layout callback. Held so we can dladdr-resolve its
    /// symbol name + serve the lifted wasm under that name.
    pub layout_callback: LayoutCallback,
}

/// Server-startup validation result.
#[derive(Debug)]
pub enum ValidationError {
    /// User's root RefAny has no JSON serializer registered. The
    /// web backend can't hydrate state on the wasm client without
    /// one. See the `AZ_REFLECT_JSON` macro in `dll/azul.h`.
    RefAnyNotSerializable,
    /// Layout callback fn-pointer could not be resolved via `dladdr`; fallback `cb_<addr>` URLs
    /// still work but are opaque unless `-rdynamic` or static export linkage is enabled.
    LayoutCallbackUnresolvable,
}

impl HeadlessApp {
    /// Construct from the pieces `run_web` already has at hand.
    pub fn new(
        app_data: RefAny,
        config: AppConfig,
        font_cache: Arc<FcFontCache>,
        window_state: FullWindowState,
        current_dom: StyledDom,
        layout_callback: LayoutCallback,
    ) -> Self {
        Self {
            app_data,
            config,
            font_cache,
            window_state,
            current_dom,
            layout_callback,
        }
    }

    /// Validates once at `run_web` startup that the app can hydrate on wasm.
    ///
    /// Returns `Err(...)` for fatal blockers (e.g. missing `RefAny` JSON serializer); non-fatal
    /// warnings such as unresolvable callback symbols are logged to stderr directly.
    pub fn validate(&self) -> Result<(), ValidationError> {
        // 1. RefAny must have a registered JSON serializer.
        let serialized = azul_layout::json::refany_serialize_to_json(&self.app_data);
        match serialized {
            azul_core::json::OptionJson::None => {
                return Err(ValidationError::RefAnyNotSerializable);
            }
            azul_core::json::OptionJson::Some(_) => {
                // Not the JSON itself: it is everything the app holds, for example a password that is being typed, and a log keeps it.
                eprintln!("[azul-web] the state of the app can be written as JSON");
                // Deserialize half (`_fromJson` lookup in RefCount) runs only in the full hydration pipeline.
            }
        }

        // 2. Layout callback should be dladdr-resolvable. Non-fatal.
        let sym = super::resolve_fn_ptr(self.layout_callback.cb as usize);
        if sym.name.starts_with("cb_") {
            eprintln!(
                "[azul-web] WARN: layout callback fn-ptr 0x{:016x} resolves to fallback `{}` (not \
                 a real symbol). The wasm client will still fetch /az/layout/{}.<hash>.wasm but \
                 the name is opaque — consider linking with `-rdynamic` or making the layout fn \
                 `pub extern \"C\"` so dladdr can recover its name.",
                self.layout_callback.cb as usize, sym.name, sym.name,
            );
        } else {
            eprintln!(
                "[azul-web] layout callback resolved: {} (addr=0x{:016x})",
                sym.name, sym.addr,
            );
        }

        Ok(())
    }
}
