//! What macOS does with a double click on a title bar: System Settings, Desktop & Dock, "Double-click a window's title bar
//! to".

use azul_layout::window_top::TitlebarDoubleClick;
use objc2_foundation::{NSString, NSUserDefaults};

/// The setting, read anew for every double click: the user changes it while the app runs.
#[must_use]
pub(super) fn double_click_setting() -> TitlebarDoubleClick {
    NSUserDefaults::standardUserDefaults()
        .stringForKey(&NSString::from_str("AppleActionOnDoubleClick"))
        .map_or(TitlebarDoubleClick::Zoom, |said| meaning(&said.to_string()))
}

/// What a value of the setting means. A Mac where nobody touched it has none, and zooms. macOS 15 calls the same thing
/// "Fill".
#[must_use]
fn meaning(said: &str) -> TitlebarDoubleClick {
    match said {
        "Minimize" => TitlebarDoubleClick::Minimize,
        "None" => TitlebarDoubleClick::Nothing,
        _ => TitlebarDoubleClick::Zoom,
    }
}

#[cfg(test)]
mod tests {
    use super::{meaning, TitlebarDoubleClick};

    #[test]
    fn the_values_of_system_settings_are_known() {
        for (said, is) in [
            ("Maximize", TitlebarDoubleClick::Zoom),
            ("Fill", TitlebarDoubleClick::Zoom),
            ("Minimize", TitlebarDoubleClick::Minimize),
            ("None", TitlebarDoubleClick::Nothing),
        ] {
            assert_eq!(meaning(said), is, "{said}");
        }
    }
}
