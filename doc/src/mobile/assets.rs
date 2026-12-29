//! The build scripts and Android/iOS templates, compiled INTO the binary.
//!
//! # Why
//!
//! `mobile build` and `mobile run` used to shell out to
//! `<project_root>/scripts/build-android.sh`, and `project_root` came from
//! `env!("CARGO_MANIFEST_DIR")` — an absolute path recorded on whatever machine
//! produced the binary. That is fine while azul-doc is only ever `cargo run`
//! from the azul checkout, and completely broken the moment it is a CI artifact
//! someone downloads: the path names a directory that does not exist on their
//! disk, so half the subcommands fail on a stat of somebody else's home folder.
//!
//! So the scripts and the templates they read travel with the binary and are
//! written out to a cache directory on first use. A downloaded azul-doc can
//! then build an APK for a crate that is not in the azul tree at all, which is
//! the actual promise of shipping it.
//!
//! # Layout
//!
//! Materialized to `<cache>/azul-doc/<version>/`, reproducing the repo-relative
//! paths the scripts expect of each other (`scripts/android/*.java` next to
//! `scripts/build-android.sh`). The scripts locate the workspace they BUILD via
//! `AZ_WORKSPACE_ROOT`, not via their own location — that is the one change
//! they needed, and it is also correct in-tree.

use std::path::{Path, PathBuf};

use crate::settings::ToolSettings;

/// Bumped whenever an embedded file changes in a way that must invalidate an
/// already-materialized cache. Cheap insurance: the directory name carries it,
/// so a stale cache is never read, only orphaned.
const ASSET_REVISION: &str = "3";

/// `(relative path, contents, executable)`
const ASSETS: &[(&str, &str, bool)] = &[
    (
        "scripts/build-android.sh",
        include_str!("../../../scripts/build-android.sh"),
        true,
    ),
    (
        "scripts/build-ios.sh",
        include_str!("../../../scripts/build-ios.sh"),
        true,
    ),
    (
        "scripts/mobile-check-all.sh",
        include_str!("../../../scripts/mobile-check-all.sh"),
        true,
    ),
    (
        "scripts/cargo_bin_path.py",
        include_str!("../../../scripts/cargo_bin_path.py"),
        false,
    ),
    (
        "scripts/android/AndroidManifest.xml",
        include_str!("../../../scripts/android/AndroidManifest.xml"),
        false,
    ),
    (
        "scripts/android/res/values/azul_theme.xml",
        include_str!("../../../scripts/android/res/values/azul_theme.xml"),
        false,
    ),
    (
        "scripts/android/res/values-night/azul_theme.xml",
        include_str!("../../../scripts/android/res/values-night/azul_theme.xml"),
        false,
    ),
    (
        "scripts/android/res/values-v31/azul_theme.xml",
        include_str!("../../../scripts/android/res/values-v31/azul_theme.xml"),
        false,
    ),
    (
        "scripts/android/res/values-night-v31/azul_theme.xml",
        include_str!("../../../scripts/android/res/values-night-v31/azul_theme.xml"),
        false,
    ),
    (
        "scripts/android/res/values-v33/azul_theme.xml",
        include_str!("../../../scripts/android/res/values-v33/azul_theme.xml"),
        false,
    ),
    (
        "scripts/android/res/values-night-v33/azul_theme.xml",
        include_str!("../../../scripts/android/res/values-night-v33/azul_theme.xml"),
        false,
    ),
    (
        "scripts/android/res/xml/azul_data_rules.xml",
        include_str!("../../../scripts/android/res/xml/azul_data_rules.xml"),
        false,
    ),
    (
        "scripts/android/AzulAuthSession.java",
        include_str!("../../../scripts/android/AzulAuthSession.java"),
        false,
    ),
    (
        "scripts/android/AzulUrl.java",
        include_str!("../../../scripts/android/AzulUrl.java"),
        false,
    ),
    (
        "scripts/android/AzulWebView.java",
        include_str!("../../../scripts/android/AzulWebView.java"),
        false,
    ),
    (
        "scripts/android/AzulActivity.java",
        include_str!("../../../scripts/android/AzulActivity.java"),
        false,
    ),
    (
        "scripts/android/AzulAccessibilityBridge.java",
        include_str!("../../../scripts/android/AzulAccessibilityBridge.java"),
        false,
    ),
    (
        "scripts/android/AzulFilePicker.java",
        include_str!("../../../scripts/android/AzulFilePicker.java"),
        false,
    ),
    // What a file shared to the app or opened with it needs: the provider that serves the files the app shares, the hand-over of the
    // intents AzulActivity forwards (it imports it), and the generator of the intent filters / Info.plist keys of an app's declared
    // document types (`build-android.sh` and `build-ios.sh` call it when the app declares any).
    (
        "scripts/android/AzulShareProvider.java",
        include_str!("../../../scripts/android/AzulShareProvider.java"),
        false,
    ),
    (
        "scripts/android/AzulOpenIntent.java",
        include_str!("../../../scripts/android/AzulOpenIntent.java"),
        false,
    ),
    (
        "scripts/documents_manifest.py",
        include_str!("../../../scripts/documents_manifest.py"),
        false,
    ),
    // Every helper `build-android.sh` compiles (it takes all of
    // scripts/android/*.java): AzulActivity imports most of them, so a cache
    // missing one fails `javac` for every app built outside the checkout.
    (
        "scripts/android/NativeGestureBridge.java",
        include_str!("../../../scripts/android/NativeGestureBridge.java"),
        false,
    ),
    (
        "scripts/android/AzulBiometric.java",
        include_str!("../../../scripts/android/AzulBiometric.java"),
        false,
    ),
    (
        "scripts/android/AzulGamepad.java",
        include_str!("../../../scripts/android/AzulGamepad.java"),
        false,
    ),
    (
        "scripts/android/AzulGeolocation.java",
        include_str!("../../../scripts/android/AzulGeolocation.java"),
        false,
    ),
    (
        "scripts/android/AzulKeyring.java",
        include_str!("../../../scripts/android/AzulKeyring.java"),
        false,
    ),
    (
        "scripts/android/AzulMediaSession.java",
        include_str!("../../../scripts/android/AzulMediaSession.java"),
        false,
    ),
    (
        "scripts/android/AzulAlarms.java",
        include_str!("../../../scripts/android/AzulAlarms.java"),
        false,
    ),
    (
        "scripts/android/AzulBackground.java",
        include_str!("../../../scripts/android/AzulBackground.java"),
        false,
    ),
    (
        "scripts/android/AzulPasskey.java",
        include_str!("../../../scripts/android/AzulPasskey.java"),
        false,
    ),
    (
        "scripts/android/AzulNotifications.java",
        include_str!("../../../scripts/android/AzulNotifications.java"),
        false,
    ),
    (
        "scripts/android/AzulPermissions.java",
        include_str!("../../../scripts/android/AzulPermissions.java"),
        false,
    ),
    (
        "scripts/android/AzulSensors.java",
        include_str!("../../../scripts/android/AzulSensors.java"),
        false,
    ),
    (
        "scripts/android/AzulSounds.java",
        include_str!("../../../scripts/android/AzulSounds.java"),
        false,
    ),
    (
        "scripts/android/AzulSpeech.java",
        include_str!("../../../scripts/android/AzulSpeech.java"),
        false,
    ),
    (
        "scripts/android/NativeTextBridge.java",
        include_str!("../../../scripts/android/NativeTextBridge.java"),
        false,
    ),
    (
        "scripts/ios/Info.plist",
        include_str!("../../../scripts/ios/Info.plist"),
        false,
    ),
    (
        "scripts/ios/entitlements.xcent",
        include_str!("../../../scripts/ios/entitlements.xcent"),
        false,
    ),
];

/// `$XDG_CACHE_HOME` / `~/.cache` / `~/Library/Caches`, plus our own subdir.
fn cache_root(settings: &ToolSettings) -> PathBuf {
    if let Some(dir) = &settings.doc_cache {
        return dir.clone();
    }
    if let Some(dir) = &settings.xdg_cache_home {
        return dir.join("azul-doc");
    }
    let home = settings
        .home_dir()
        .unwrap_or_else(|| settings.temp_dir.clone());
    if cfg!(target_os = "macos") {
        home.join("Library").join("Caches").join("azul-doc")
    } else {
        home.join(".cache").join("azul-doc")
    }
}

/// Write the embedded assets out (if not already current) and return the
/// directory that now contains `scripts/`.
///
/// Prefers the live repo when we are running inside one: an in-tree edit to
/// `build-android.sh` should take effect without recompiling azul-doc, which is
/// how it was developed and how it will keep being debugged.
pub fn ensure(project_root: Option<&Path>, settings: &ToolSettings) -> anyhow::Result<PathBuf> {
    if let Some(root) = project_root {
        if root.join("scripts").join("build-android.sh").is_file() {
            return Ok(root.to_path_buf());
        }
    }

    let dir = cache_root(settings).join(format!("{}-{ASSET_REVISION}", env!("CARGO_PKG_VERSION")));
    for (rel, contents, exec) in ASSETS {
        let path = dir.join(rel);
        // Content-compare rather than blindly rewriting: several azul-doc
        // processes can run at once (the e2e matrix does), and rewriting a
        // script another process is mid-read truncates it under them.
        if std::fs::read_to_string(&path).ok().as_deref() == Some(*contents) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Write-then-rename so a reader never observes a partial file.
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, contents)?;
        std::fs::rename(&tmp, &path)?;
        if *exec {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
            }
        }
    }
    Ok(dir)
}

#[cfg(test)]
#[path = "assets_test.rs"]
mod assets_test;
