//! The preview of a widget: its `Dom`, laid out and drawn by the CPU renderer of the engine, in
//! each look of the page.
//!
//! A look is a widget theme (Flora or flat) and a color mode (light or dark). The widget is built
//! inside a `ThemeScope` of the theme, the window gets the same theme and mode, and the widget
//! stands on `system:window-background`, so the stage is the ground of the look. The widget is laid
//! out in a stage wide enough for any widget and the picture is cut to what is not ground, plus a
//! margin: a size that came from the layout would clip every widget whose own width the layout
//! does not know when it measures.

use std::collections::BTreeMap;

use azul_core::{
    app_theme::ThemeScope,
    dom::{Dom, DomId, NodeType},
    geom::LogicalSize,
    window::{DarkLightMode, OptionDarkLightMode},
};
use azul_css::{codegen::ir::Module, AzString};
use azul_layout::{
    callbacks::ExternalSystemCallbacks,
    cpurender::{
        render_with_font_manager_and_scroll, CpuRenderState, RenderOptions, ScrollOffsetMap,
    },
    window_state::FullWindowState,
    LayoutWindow,
};

use super::{def::Surface, eval};
use crate::settings::ToolSettings;

/// Device pixels per CSS pixel of the pictures. The page declares the CSS size, so a screen of
/// twice the density gets one device pixel per picture pixel.
pub const SCALE: u32 = 2;

/// The widest stage a widget is laid out in, in CSS pixels, when its definition names none.
const DEFAULT_BOUND: f32 = 560.0;
/// The tallest a picture may get, in CSS pixels.
const MAX_HEIGHT: f32 = 720.0;
/// The margin around the widget, in CSS pixels.
const MARGIN: u32 = 8;

/// A look of the page: a widget theme and a color mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Look {
    pub flora: bool,
    pub dark: bool,
}

impl Look {
    /// Every look, in the order the page lists them.
    pub const ALL: [Self; 4] = [
        Self {
            flora: true,
            dark: false,
        },
        Self {
            flora: true,
            dark: true,
        },
        Self {
            flora: false,
            dark: false,
        },
        Self {
            flora: false,
            dark: true,
        },
    ];

    /// The name of the widget theme, as `AppConfig::with_theme` takes it.
    #[must_use]
    pub const fn theme(self) -> &'static str {
        if self.flora {
            "flora"
        } else {
            "flat"
        }
    }

    /// `flora-light`, `flat-dark`: the part of the file name and of the `data-look` attribute.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match (self.flora, self.dark) {
            (true, false) => "flora-light",
            (true, true) => "flora-dark",
            (false, false) => "flat-light",
            (false, true) => "flat-dark",
        }
    }

    const fn mode(self) -> DarkLightMode {
        if self.dark {
            DarkLightMode::Dark
        } else {
            DarkLightMode::Light
        }
    }
}

/// One drawn preview: straight RGBA, `SCALE` device pixels per CSS pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    /// Width in device pixels.
    pub width: u32,
    /// Height in device pixels.
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The ground of the look: the color of the stage the widget stands on.
    pub ground: [u8; 3],
}

/// What a render draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rendered {
    Picture(Shot),
    /// The widget draws nothing: the stage is all ground.
    Blank,
}

impl Shot {
    /// The width in CSS pixels, as the page declares it.
    #[must_use]
    pub const fn css_width(&self) -> u32 {
        self.width / SCALE
    }

    /// The height in CSS pixels, as the page declares it.
    #[must_use]
    pub const fn css_height(&self) -> u32 {
        self.height / SCALE
    }

    /// The ground as `#rrggbb`.
    #[must_use]
    pub fn ground_hex(&self) -> String {
        format!(
            "#{:02x}{:02x}{:02x}",
            self.ground[0], self.ground[1], self.ground[2]
        )
    }

    /// `full` cut to the pixels that are not ground, with `margin` device pixels around them;
    /// `None` when every pixel is ground.
    #[must_use]
    pub fn cut_to_content(width: u32, height: u32, rgba: &[u8], margin: u32) -> Option<Self> {
        let ground = [rgba[0], rgba[1], rgba[2]];
        let differs = |px: &[u8]| (0..3).any(|c| px[c].abs_diff(ground[c]) > 3) || px[3] < 252;
        let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0u32, 0u32);
        for y in 0..height {
            let row = &rgba[(y * width * 4) as usize..((y + 1) * width * 4) as usize];
            for (x, px) in row.chunks_exact(4).enumerate() {
                if differs(px) {
                    let x = x as u32;
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        if x0 == u32::MAX {
            return None;
        }
        // An even size and origin: the picture is declared in CSS pixels of `SCALE` device pixels.
        let left = (x0.saturating_sub(margin) / SCALE) * SCALE;
        let top = (y0.saturating_sub(margin) / SCALE) * SCALE;
        let right =
            ((x1 + 1 + margin).min(width).div_ceil(SCALE) * SCALE).min(width / SCALE * SCALE);
        let bottom =
            ((y1 + 1 + margin).min(height).div_ceil(SCALE) * SCALE).min(height / SCALE * SCALE);
        let (w, h) = (right - left, bottom - top);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in top..bottom {
            let start = ((y * width + left) * 4) as usize;
            out.extend_from_slice(&rgba[start..start + (w * 4) as usize]);
        }
        Some(Self {
            width: w,
            height: h,
            rgba: out,
            ground,
        })
    }
}

/// The fonts, the icons and the settings every preview shares.
pub struct Renderer {
    fonts: azul_layout::FontContext,
    icons: azul_core::icon::SharedIconProvider,
    settings: ToolSettings,
}

impl Renderer {
    /// Loads the fonts and registers the Material icons (heavy: once per run).
    ///
    /// # Errors
    /// The font context cannot be built.
    pub fn new(settings: &ToolSettings) -> Result<Self, String> {
        let fonts = crate::reftest::autodoc::init_screenshot_font_context()?;
        let mut handle = azul_layout::icon::create_default_icon_provider();
        if !azul_layout::icon::register_embedded_material_icons(&mut handle, material_icons::FONT) {
            return Err("the Material icons font could not be registered".to_string());
        }
        Ok(Self {
            fonts,
            icons: azul_core::icon::SharedIconProvider::from_handle(handle),
            settings: settings.clone(),
        })
    }

    /// Draws the `Dom` the IR `module` builds, in `look`. `stage` is the width and height the
    /// widget is laid out in (0 for the room any widget needs). `surface` says whether the
    /// picture is the widget or the content of the window it opens, and `backdrop` is a color
    /// behind it.
    ///
    /// # Errors
    /// The IR cannot be evaluated, or layout or rendering fails.
    pub fn render(
        &self,
        module: &Module,
        stage: (u32, u32),
        surface: Surface,
        backdrop: Option<&str>,
        frame: bool,
        look: Look,
    ) -> Result<Rendered, String> {
        // The widget is built for the theme: a widget without a pinned theme follows the scope.
        let widget = {
            let _scope = ThemeScope::enter(AzString::from(look.theme()));
            eval::eval_dom(module)?
        };
        let widget = match surface {
            Surface::Widget => widget,
            Surface::Window => window_content(&widget).ok_or_else(|| {
                "the widget builds no <transient-window>: remove surface=\"window\" from its definition"
                    .to_string()
            })?,
        };
        let page_css = format!(
            "margin: 0; padding: {MARGIN}px; background: system:window-background; \
             overflow: hidden;"
        );
        // The stage is the containing block of a widget that positions itself (a terminal,
        // a map fills it), so such a widget covers the stage and not the whole picture.
        let mut stage_css = String::from("position: relative;");
        if stage.0 > 0 {
            stage_css.push_str(&format!(" width: {}px;", stage.0));
        }
        if stage.1 > 0 {
            stage_css.push_str(&format!(" height: {}px;", stage.1));
        }
        if let Some(color) = backdrop {
            stage_css.push_str(&format!(" background: {color};"));
        }
        if frame {
            // Half grey over either ground: seen on the light page and on the dark one.
            stage_css.push_str(" border: 1px solid #80808099;");
        }
        let page = Dom::create_body()
            .with_css(&page_css)
            .with_child(Dom::create_div().with_css(&stage_css).with_child(widget));

        let mut lw = LayoutWindow::from_font_context(&self.fonts)
            .map_err(|e| format!("LayoutWindow: {e:?}"))?;
        lw.set_settings(self.settings.layout.clone());
        lw.app_theme = AzString::from(look.theme());
        lw.mode = OptionDarkLightMode::Some(look.mode());
        lw.set_icon_provider(self.icons.clone());

        let width = if stage.0 > 0 {
            (stage.0 + 2 * MARGIN) as f32
        } else {
            DEFAULT_BOUND
        };
        let height = if stage.1 > 0 {
            (stage.1 + 2 * MARGIN) as f32
        } else {
            MAX_HEIGHT
        };
        let mut ws = FullWindowState {
            mode: look.mode(),
            ..FullWindowState::default()
        };
        ws.size.dimensions = LogicalSize { width, height };
        ws.size.dpi = 96;
        lw.current_window_state = ws.clone();

        let styled = lw.style_user_dom_for(page, &ws);
        let rr = azul_core::resources::RendererResources::default();
        let ext = ExternalSystemCallbacks::rust_internal();
        let mut debug_messages = None;
        lw.layout_and_generate_display_list(styled, &ws, &rr, &ext, &mut debug_messages)
            .map_err(|e| format!("layout: {e}"))?;

        let mut results = std::mem::take(&mut lw.layout_results);
        let root = results
            .remove(&DomId::ROOT_ID)
            .ok_or_else(|| "no layout result".to_string())?;
        // The display lists of the nested views (maps, terminals, lists) draw over their
        // placeholders.
        let views: BTreeMap<DomId, std::sync::Arc<_>> = results
            .iter()
            .map(|(id, r)| (*id, r.display_list.clone()))
            .collect();
        lw.layout_results = results;

        let mut cache = azul_layout::glyph_cache::GlyphCache::new();
        cache.set_text_aa(self.settings.text_aa.into());
        let state =
            CpuRenderState::new(ScrollOffsetMap::new()).with_virtual_view_display_lists(views);
        let pixmap = render_with_font_manager_and_scroll(
            &root.display_list,
            &rr,
            &lw.font_manager,
            RenderOptions {
                width,
                height,
                dpi_factor: SCALE as f32,
            },
            &mut cache,
            &state,
        )
        .map_err(|e| format!("render: {e}"))?;
        Ok(
            Shot::cut_to_content(pixmap.width, pixmap.height, pixmap.data(), MARGIN * SCALE)
                .map_or(Rendered::Blank, Rendered::Picture),
        )
    }
}

/// The content of the first `<transient-window>` of `dom`: what the window a widget opens
/// shows. The widget keeps it in a window node that the shell opens as a window of its own.
fn window_content(dom: &Dom) -> Option<Dom> {
    if matches!(dom.root.node_type, NodeType::TransientWindow(_)) {
        let mut content = Dom::create_div();
        for child in dom.children.as_ref() {
            content = content.with_child(child.clone());
        }
        return Some(content);
    }
    dom.children.as_ref().iter().find_map(window_content)
}
