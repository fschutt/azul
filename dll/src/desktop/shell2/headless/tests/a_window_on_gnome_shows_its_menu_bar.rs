//! A window with a menu bar shows that bar on every Linux desktop, GNOME included.
//!
//! In a GNOME session the engine used to leave the bar out of the window, because GNOME's top bar was meant to show it. The code that
//! hands the menu to GNOME was not compiled in, and GNOME itself no longer shows menus of other programs since version 3.32. So a
//! person on Ubuntu saw no File menu at all, in the window or in the top bar.

use azul_core::menu::{Menu, MenuItem, StringMenuItem};
use azul_css::env::MapEnv;
use azul_layout::widgets::menubar::{MENUBAR_CLASS, MENUBAR_ITEM_CLASS};

use super::*;
use crate::desktop::{app_settings::AppSettings, shell2::common::app_shared::AppShared};

const PAGE: &str = "the-page";

/// A page with the menus File and Edit.
extern "C" fn page_with_menus(_data: RefAny, _info: LayoutCallbackInfo) -> Dom {
    let menus = ["File", "Edit"].map(|name| MenuItem::String(StringMenuItem::create(name.into())));
    Dom::create_body()
        .with_menu_bar(Menu::create(menus.to_vec().into()))
        .with_css("margin: 0px; height: 100%;")
        .with_child(Dom::create_div().with_class(PAGE.into()).with_css("height: 50px;"))
}

/// A window of an app that was started in the environment `env`.
fn window_started_in(env: &MapEnv) -> HeadlessWindow {
    use azul_core::icon::{IconProviderHandle, SharedIconProvider};

    let config = AppConfig::default();
    let mut options = WindowCreateOptions::default();
    options.window_state.layout_callback = LayoutCallback {
        cb: page_with_menus,
        ctx: OptionRefAny::None,
    };
    options.window_state.size.dimensions = LogicalSize::new(400.0, 300.0);
    let mut window = HeadlessWindow::with_app_shared(
        options,
        Arc::new(RefCell::new(RefAny::new(()))),
        event::SharedUndoManager::new(),
        Arc::new(AppShared::with_settings(&config, AppSettings::from_lookup(env))),
        config,
        SharedIconProvider::from_handle(IconProviderHandle::default()),
        Arc::new(FcFontCache::default()),
        None,
    )
    .expect("a window");
    inject_harness_font(&window);
    window.regenerate_layout().expect("the first layout");
    window
}

#[test]
fn a_menu_bar_stands_above_the_page_on_every_desktop() {
    let desktops = ["ubuntu:GNOME", "GNOME", "GNOME-Classic:GNOME", "KDE", "XFCE", ""];
    for desktop in desktops {
        let env = MapEnv::new()
            .with("XDG_CURRENT_DESKTOP", desktop)
            .with("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus");
        let window = window_started_in(&env);

        let bars = rects_by_class(&window, MENUBAR_CLASS);
        assert_eq!(bars.len(), 1, "on {desktop:?} the window has {} menu bars", bars.len());
        assert!(bars[0].size.height > 0.0, "on {desktop:?} the bar has no height: {bars:?}");
        assert_eq!(rects_by_class(&window, MENUBAR_ITEM_CLASS).len(), 2, "File and Edit on {desktop:?}");

        let page = rects_by_class(&window, PAGE);
        assert!(
            page[0].origin.y >= bars[0].origin.y + bars[0].size.height,
            "on {desktop:?} the page {page:?} starts below the bar {bars:?}"
        );
    }
}
