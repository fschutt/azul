//! Source-level contract of the asset paths in the activity's `android:configChanges` (ledger A11Y-6).
//!
//! A change of the contrast level, of the wallpaper colours and of any runtime resource overlay is a change of the app's asset paths
//! (`ActivityInfo.CONFIG_ASSETS_PATHS`). An activity that does not name it is made again by the system, and a native app cannot be made
//! again in its process (`AzulActivity.onDestroy` ends it): the person changes a setting and the app starts again, cold. The token is
//! `assetsPaths`; the platform jar of API 34 does not know it (`aapt2 link` refuses the token and a number alike), so the build script
//! links the manifest against the newest installed platform of 36 or later and adds the token there. The lab measured it on Android 14:
//! without the token the app was made again in a new process at every change (`wm_relaunch_activity ... 80000000`), with it the app lived
//! through both changes in place (run 47867703129, rows `live-contrast-before` and `live-contrast-assets36`).
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_asset_paths_contract.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The manifest template names no token the android-34 jar refuses: every build that links against it (the control APKs of the lab, an
/// app built on a machine with the platform of 34 only) must still link; the build script adds the token where the platform knows it.
#[test]
fn the_manifest_template_has_no_token_the_platform_of_34_refuses() {
    let manifest = read("scripts/android/AndroidManifest.xml");
    assert!(!manifest.contains("assetsPaths"), "the template links against android-34: the token is added by the build script (scripts/build-android.sh)");
}

/// The build script links against a platform of 36 or later when one is installed, adds the token to the activity's list exactly then, and
/// says so when it cannot; the Java is still compiled against the platform of 34 (nothing newer than the minimum the code was written for).
#[test]
fn the_build_adds_the_asset_paths_where_the_platform_knows_the_token() {
    let script = read("scripts/build-android.sh");
    assert!(script.contains("if (( api >= 36 && api > LINK_API )) && [[ -f \"$candidate/android.jar\" ]]; then"), "the newest installed platform of 36 or later");
    let extra = script.find("CONFIG_CHANGES_EXTRA=\"|assetsPaths\"").expect("the token is added");
    let guard = script[..extra].rfind("if (( LINK_API >= 36 )); then").expect("and only when the manifest is linked against such a platform");
    assert!(guard < extra, "the guard is the condition of the assignment");
    assert!(script.contains("a change of the contrast level restarts this app"), "without such a platform the build says what it costs");
    assert!(script.contains("-e \"s#\\(android:configChanges=\\\"[^\\\"]*\\)\\\"#\\1$CONFIG_CHANGES_EXTRA\\\"#\""), "the token goes at the end of the activity's list");
    let link = script.find("\"$BT/aapt2\" link").expect("the manifest is linked");
    assert!(script[link..].contains("-I \"$LINK_PLATFORM/android.jar\""), "against the platform that knows the token");
    assert!(script.contains("-classpath \"$PLATFORM/android.jar\""), "the Java is compiled against the platform of 34, as it was");
}

/// The CI that builds the shipped APKs, the lab and the QA's a11y session installs the platform, or the token would silently not be there.
#[test]
fn the_ci_that_builds_the_apks_installs_the_platform_of_36() {
    for path in [
        ".github/workflows/demos.yml",
        "scripts/ci/sdk_install.sh",
        "scripts/ci/android_lab_common.sh",
        "scripts/ci/android_build_app.sh",
        "scripts/ci/android_build_all.sh",
        "scripts/ci/a11y_job.sh", // its QA session changes the contrast level under the running app
    ] {
        assert!(read(path).contains("\"platforms;android-36\""), "{path} installs platforms;android-36");
    }
}
