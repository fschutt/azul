//! The windows that the pages are made of: one window without a screen for each look of a route. It lays the route out as the desktop does
//! (the theme of the app, its words, its icons, the widgets of form controls), and no callback of the app runs but its layouts.

use std::{cell::RefCell, sync::Arc};

use azul_core::{
    dom::DomId,
    icon::SharedIconProvider,
    id::NodeId,
    refany::RefAny,
    resources::{AppConfig, OptionRouteMatch, RouteMatch},
    styled_dom::StyledDom,
    window::OptionDarkLightMode,
};
use azul_css::system::{defaults, DarkLightMode, SystemLanguage, SystemStyle};
use azul_layout::{callbacks::OptionCallback, window::LayoutWindow, window_state::WindowCreateOptions};
use rust_fontconfig::{registry::FcFontRegistry, FcFontCache};

use super::page::Trees;
use crate::desktop::shell2::{
    common::{app_shared::AppShared, event::SharedUndoManager},
    headless::HeadlessWindow,
};

/// What `App::run` hands over: the app as it would open its first window.
pub struct Stage {
    pub app_data: RefAny,
    pub undo_manager: SharedUndoManager,
    pub app_shared: Arc<AppShared>,
    pub config: AppConfig,
    pub fc_cache: Arc<FcFontCache>,
    pub font_registry: Option<Arc<FcFontRegistry>>,
    pub font_manager: Option<Arc<azul_layout::font_traits::FontManager<azul_css::props::basic::FontRef>>>,
    pub window: WindowCreateOptions,
    pub app_icon: Option<azul_css::AzString>,
}

/// The desktop that a page is rendered for: always the same one, so that two computers pack the same file. The colours that the web has a
/// word for (the canvas, the ring of the focus) come from the browser.
fn desktop(dark: bool, config: &AppConfig) -> SystemStyle {
    let mut style = if dark { defaults::gnome_adwaita_dark() } else { defaults::gnome_adwaita_light() };
    style.language = language(config);
    style
}

/// The language of the pages: the first one that the app has texts in, on every computer the same.
#[must_use]
pub fn language(config: &AppConfig) -> SystemLanguage {
    let first = config.fluent_locales.as_ref().first().map_or("en-US", |pair| pair.key.as_str());
    SystemLanguage::resolve(first, config.localization.known_languages.as_ref())
}

/// The modes that the app shows: light and dark, or the one it asks for (`true` is dark).
#[must_use]
pub fn modes(config: &AppConfig) -> Vec<bool> {
    match config.mode {
        OptionDarkLightMode::Some(mode) => vec![mode == DarkLightMode::Dark],
        OptionDarkLightMode::None => vec![false, true],
    }
}

/// The provider of the icons, shared by all windows of the run.
pub fn icons(config: &mut AppConfig) -> SharedIconProvider {
    SharedIconProvider::from_handle(core::mem::take(&mut config.icon_provider))
}

impl Stage {
    /// Lays out `route` for a window of `width` pixels.
    ///
    /// # Errors
    ///
    /// The sentence of the layout.
    pub fn show(&self, icons: &SharedIconProvider, route: &RouteMatch, layout: &azul_core::callbacks::LayoutCallback, width: f32, dark: bool) -> Result<HeadlessWindow, String> {
        let mut options = self.window.clone();
        options.create_callback = OptionCallback::None;
        options.mode = OptionDarkLightMode::None;
        options.window_state.layout_callback = layout.clone();
        options.window_state.active_route = OptionRouteMatch::Some(route.clone());
        let height = options.window_state.size.dimensions.height;
        // A phone is higher than wide.
        options.window_state.size.dimensions.height = if width < 600.0 { height.max(width * 1.8) } else { height };
        options.window_state.size.dimensions.width = width;
        options.window_state.mode = if dark { DarkLightMode::Dark } else { DarkLightMode::Light };
        let mut config = self.config.clone();
        config.system_style = desktop(dark, &self.config);
        let mut window = HeadlessWindow::with_app_shared(
            options,
            Arc::new(RefCell::new(self.app_data.clone())),
            self.undo_manager.clone(),
            Arc::clone(&self.app_shared),
            config,
            icons.clone(),
            Arc::clone(&self.fc_cache),
            self.font_registry.clone(),
        )
        .map_err(|e| format!("{e:?}"))?;
        if let Some(fonts) = &self.font_manager {
            window.share_registered_fonts(&fonts.registered_fonts);
        }
        let _ = window.regenerate_layout_inner()?;
        Ok(window)
    }
}

impl Trees for LayoutWindow {
    fn tree(&self, id: DomId) -> Option<&StyledDom> {
        self.layout_results.get(&id).map(|result| &result.styled_dom)
    }
    fn view(&self, dom: DomId, node: NodeId) -> Option<DomId> {
        self.virtual_view_manager.get_nested_dom_id(dom, node)
    }
}

/// The widths at which the app builds or styles itself anew: those of its style sheets and those its layout asked for.
#[must_use]
pub fn breaks(window: &LayoutWindow) -> Vec<f32> {
    use azul_core::callbacks::SizeQueryAxis;
    let mut widths: Vec<f32> = window.recorded_size_queries.0.iter().filter(|query| query.axis == SizeQueryAxis::Width).map(|query| query.threshold_px).collect();
    for result in window.layout_results.values() {
        if let Some((breaks, _)) = result.styled_dom.css_property_cache.ptr.viewport_breakpoints() {
            widths.extend(breaks);
        }
    }
    widths.retain(|width| width.is_finite() && *width > 0.0);
    widths
}
