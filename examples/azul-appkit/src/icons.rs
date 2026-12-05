//! The vector icons the kit draws itself, for names azul's Material font lacks.
//!
//! The classic Material Icons font has `functions` (a sigma) and no `fx`. The kit's own pack
//! holds that one: `function`, the name Material Symbols gives it. Each icon is an SVG in the
//! Material style: a 24 unit grid, strokes 2 units wide, painted only in `currentColor`, so it
//! takes the ink of its node as a glyph does. `ui::add_kit_icons` registers them. A name here
//! must not be a name of the Material font: the sweep (`icon_names_test`) says so.

/// The pack the kit's own icons are registered in.
pub const KIT_PACK: &str = "azul-appkit";

/// The kit's own icons: (the name an app asks for, the SVG document).
pub static KIT_SVG_ICONS: &[(&str, &str)] = &[("function", include_str!("../icons/function.svg"))];
