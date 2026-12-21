//! Who an Azlin app is, at run time. Every app has its id, its names and its icon in the `app.toml` and `icon.png` next to its
//! crate (doc/app_metadata.md); the packages of every system are made from them, and a running program says the same through
//! this crate:
//!
//! ```text
//! azlin_app_identity::this_app!().create_app(RefAny::new(state), config).run(window);
//! ```
//!
//! The id goes into `AppConfig::app_id`: the Wayland `app_id` and the X11 class (a shell finds `<id>.desktop` by it), the
//! Windows AppUserModelID, the sender of a notification. A program inside a package has its icon from there. One that was
//! started bare, from a terminal or a download folder, shows the one it carries: in the Dock of macOS, in its windows on
//! Linux and Windows.

use azul::{
    app::{App, AppConfig},
    callbacks::RefAny,
    error::ResultRawImageDecodeImageError,
    image::{ImageRef, RawImage},
    vec::U8VecRef,
};

/// The files of an app, compiled in by [`this_app!`].
#[derive(Clone, Copy, Debug)]
pub struct AppIdentity {
    toml: &'static str,
    icon_png: &'static [u8],
}

/// The [`AppIdentity`] of the crate that writes this: its `app.toml` and `icon.png`.
#[macro_export]
macro_rules! this_app {
    () => {
        $crate::AppIdentity::new(
            include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/app.toml")),
            include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/icon.png")),
        )
    };
}

/// The pack and the name the icon is registered under.
static PACK: &str = "azlin-app";
static ICON: &str = "azlin-app-icon";

impl AppIdentity {
    /// The texts of `app.toml` and the bytes of `icon.png`.
    #[must_use]
    pub const fn new(toml: &'static str, icon_png: &'static [u8]) -> Self {
        Self { toml, icon_png }
    }

    /// `[app] bundle_id`: `io.azlin.<slug>`.
    #[must_use]
    pub fn id(&self) -> &'static str {
        value_of(self.toml, "app", "bundle_id").unwrap_or_default()
    }

    /// `[app] package`: the name of the program (`AzNotes`).
    #[must_use]
    pub fn package(&self) -> &'static str {
        value_of(self.toml, "app", "package").unwrap_or_default()
    }

    /// `icon.png`: the icon at 256 x 256.
    #[must_use]
    pub const fn icon_png(&self) -> &'static [u8] {
        self.icon_png
    }

    /// `[name]` in `lang` (`en`, `de`), the English one for a language without its own.
    #[must_use]
    pub fn name(&self, lang: &str) -> &'static str {
        value_of(self.toml, "name", lang)
            .or_else(|| value_of(self.toml, "name", "en"))
            .unwrap_or_default()
    }

    /// `App::create` of this app: `config` with the id, and the icon of a program that runs without a package.
    #[must_use]
    pub fn create_app(&self, data: RefAny, config: AppConfig) -> App {
        let mut config = config.with_app_id(self.id());
        let icon = shows_its_own_icon() && self.register_icon(&mut config);
        let mut app = App::create(data, config);
        if icon {
            app.set_app_icon(ICON);
        }
        app
    }

    /// Registers the icon in the icon provider of `config`; whether the picture could be read.
    fn register_icon(&self, config: &mut AppConfig) -> bool {
        let ResultRawImageDecodeImageError::Ok(raw) = RawImage::decode_image_bytes_any(U8VecRef::from(self.icon_png)) else {
            return false;
        };
        let Some(image) = ImageRef::create_rawimage(raw).into_option() else {
            return false;
        };
        config.icon_provider.register_image_icon(PACK, ICON, image);
        true
    }
}

/// Whether this program has nothing that brings its icon: not on a phone, not inside a `.app`, and not a Windows program with the
/// icon linked into it (`scripts/demo_build.py` says so when it compiles this crate): that one has every size, `icon.png` only one.
fn shows_its_own_icon() -> bool {
    !cfg!(any(target_os = "android", target_os = "ios"))
        && !(cfg!(windows) && option_env!("AZ_APP_ICON_LINKED").is_some())
        && std::env::current_exe().map_or(true, |exe| !is_in_macos_app(&exe))
}

/// `X.app/Contents/MacOS/<program>`.
fn is_in_macos_app(exe: &std::path::Path) -> bool {
    let mut up = exe.ancestors().skip(1);
    up.next().is_some_and(|p| p.ends_with("Contents/MacOS"))
        && up.nth(1).and_then(std::path::Path::extension).is_some_and(|e| e.eq_ignore_ascii_case("app"))
}

/// The text of `key` in the table `[table]` of an `app.toml`: these files write such a value as one basic string on one line
/// (`key = "value"   # comment`), and a test reads those of every app. The checks and the packages read them with a TOML parser.
fn value_of(toml: &'static str, table: &str, key: &str) -> Option<&'static str> {
    let mut here = false;
    for line in toml.lines().map(str::trim) {
        if let Some(head) = line.strip_prefix('[') {
            here = head.split(']').next() == Some(table);
            continue;
        }
        let value = line
            .strip_prefix(key)
            .filter(|_| here)
            .and_then(|rest| rest.trim_start().strip_prefix('='))
            .and_then(|rest| rest.trim_start().strip_prefix('"'))
            .and_then(|rest| rest.split('"').next());
        if value.is_some_and(|v| !v.is_empty()) {
            return value;
        }
    }
    None
}

#[cfg(test)]
#[path = "lib_test.rs"]
mod tests;
