//! Source contract checks for Android manifest attributes and APK resource packaging.
//!
//! Verifies that `AzulTheme` matches the engine's light/dark window background
//! colors (including Android 12+ splash background) and that hardware features for
//! camera/mic/location/Wi-Fi permissions are optional with coarse location paired.

use std::{fs, path::Path};

fn read(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// The XML without its comments (a comment may mention an attribute the file does not set).
fn xml_code(rel: &str) -> String {
    let mut text = read(rel);
    while let Some(start) = text.find("<!--") {
        let end = text[start..]
            .find("-->")
            .map(|e| start + e + 3)
            .expect("an unterminated comment");
        text.replace_range(start..end, "");
    }
    text
}

/// Activity `windowBackground` and Android 12+ splash background match the engine's light/dark defaults.
#[test]
fn the_activity_window_is_the_engines_colour_in_both_modes() {
    let manifest = xml_code("scripts/android/AndroidManifest.xml");
    let application = &manifest[manifest.find("<application").expect("the application element")..];
    let application = &application[..application.find('>').unwrap()];
    assert!(
        application.contains("android:theme=\"@style/AzulTheme\""),
        "the application has the azul theme: {application}"
    );

    for (file, colour, parent) in [
        ("scripts/android/res/values/azul_theme.xml", "#FFFFFF", "android:Theme.Material.Light.NoActionBar"),
        ("scripts/android/res/values-night/azul_theme.xml", "#000000", "android:Theme.Material.NoActionBar"),
    ] {
        let xml = xml_code(file);
        assert!(
            xml.contains(&format!("<color name=\"azul_window_background\">{colour}</color>")),
            "{file}: the window colour"
        );
        assert!(
            xml.contains(&format!("<style name=\"AzulTheme\" parent=\"{parent}\">")),
            "{file}: the theme"
        );
        assert!(
            xml.contains("<item name=\"android:windowBackground\">@color/azul_window_background</item>"),
            "{file}"
        );
    }
    for (file, parent) in [
        ("scripts/android/res/values-v31/azul_theme.xml", "android:Theme.Material.Light.NoActionBar"),
        ("scripts/android/res/values-night-v31/azul_theme.xml", "android:Theme.Material.NoActionBar"),
    ] {
        let xml = xml_code(file);
        assert!(
            xml.contains(&format!("<style name=\"AzulTheme\" parent=\"{parent}\">")),
            "{file}"
        );
        assert!(
            xml.contains("<item name=\"android:windowSplashScreenBackground\">@color/azul_window_background</item>"),
            "{file}: the Android 12+ starting window's background"
        );
    }
    // Colors must match css/src/system.rs.
    let system = read("css/src/system.rs");
    let light = &system[system.find("pub fn android_material_light()").unwrap()..];
    assert!(
        light[..600].contains("background: OptionColorU::Some(ColorU::new_rgb(255, 255, 255))"),
        "light is white"
    );
    let dark = &system[system.find("pub fn android_holo_dark()").unwrap()..];
    assert!(
        dark[..600].contains("background: OptionColorU::Some(ColorU::new_rgb(0, 0, 0))"),
        "dark is black"
    );
}

/// A start by anything but the launcher (a tap on a notification, "Open with", a task started again) gets the system's SOLID COLOUR splash screen: the
/// window colour with no icon. In the night mode that colour is black, so the window the person looks at while the first layout runs is empty and black
/// (ledger WPS-2: 1.1 to 1.4 s). `windowSplashScreenBehavior` = `icon_preferred` (API 33) is the platform's switch for an app that never wants an empty
/// splash screen. The night qualifier wins over the API level in the system's choice of resources, so the night folder needs its own copy.
#[test]
fn the_splash_screen_shows_the_icon_for_every_start_on_android_13() {
    for (file, parent, v31) in [
        (
            "scripts/android/res/values-v33/azul_theme.xml",
            "android:Theme.Material.Light.NoActionBar",
            "scripts/android/res/values-v31/azul_theme.xml",
        ),
        (
            "scripts/android/res/values-night-v33/azul_theme.xml",
            "android:Theme.Material.NoActionBar",
            "scripts/android/res/values-night-v31/azul_theme.xml",
        ),
    ] {
        let xml = xml_code(file);
        assert!(xml.contains(&format!("<style name=\"AzulTheme\" parent=\"{parent}\">")), "{file}: the theme");
        for item in [
            "<item name=\"android:windowBackground\">@color/azul_window_background</item>",
            "<item name=\"android:colorBackground\">@color/azul_window_background</item>",
            "<item name=\"android:windowSplashScreenBackground\">@color/azul_window_background</item>",
            "<item name=\"android:windowSplashScreenBehavior\">icon_preferred</item>",
        ] {
            assert!(xml.contains(item), "{file} lacks {item}");
        }
        // the API 31 folder of the same mode has everything but the behaviour: the two themes differ in nothing else
        let older = xml_code(v31);
        assert!(!older.contains("windowSplashScreenBehavior"), "{v31}: the attribute is API 33, an older platform has no such attribute");
        for item in older.lines().filter(|l| l.contains("<item ")) {
            assert!(xml.contains(item.trim()), "{file} does not carry the item of {v31}: {item}");
        }
    }
}

/// Android copies the files and settings of an app into the cloud account of the phone's owner, unless the app says no. The mails, the notes and
/// the texts of planned notifications (`AzulAlarms.java`) of our apps are such files.
#[test]
fn the_data_of_an_app_stays_on_the_phone() {
    let manifest = xml_code("scripts/android/AndroidManifest.xml");
    let application = &manifest[manifest.find("<application").expect("the application element")..];
    let application = &application[..application.find('>').unwrap()];
    for attribute in ["android:allowBackup=\"false\"", "android:dataExtractionRules=\"@xml/azul_data_rules\""] {
        assert!(application.contains(attribute), "the application lacks {attribute}: {application}");
    }
    let rules = xml_code("scripts/android/res/xml/azul_data_rules.xml");
    for way in ["cloud-backup", "device-transfer"] {
        let start = rules.find(&format!("<{way}>")).unwrap_or_else(|| panic!("{way}"));
        let end = rules.find(&format!("</{way}>")).unwrap_or_else(|| panic!("{way}"));
        for domain in ["root", "file", "database", "sharedpref", "external"] {
            assert!(rules[start..end].contains(&format!("<exclude domain=\"{domain}\" path=\".\" />")), "{way} takes {domain} along");
        }
        assert!(!rules[start..end].contains("<include"), "{way}");
    }
}

/// Theme resources are compiled and linked into every APK, even without a generated icon.
#[test]
fn the_theme_is_compiled_into_every_apk() {
    let script = read("scripts/build-android.sh");
    let copy = script
        .find("cp -R \"$ASSET_ROOT/scripts/android/res/.\" \"$BUILD_DIR/res/\"")
        .expect("the theme resources are copied into the build's res directory");
    let icon = script
        .find("if [[ -f \"$ASSET_ROOT/scripts/demo_icon.py\"")
        .expect("the icon block");
    let icon_end = icon + script[icon..].find("\nfi\n").expect("the icon block ends");
    let compile = script
        .find("\"$BT/aapt2\" compile --dir \"$BUILD_DIR/res\"")
        .expect("the resources are compiled");
    assert!(copy < icon, "the theme is copied before the icon is added to the same directory");
    assert!(compile > icon_end, "the compile is outside the icon block: it runs for every APK");
    assert!(
        script.contains("$( [[ -f compiled-res.zip ]] && echo compiled-res.zip )"),
        "and the link takes the compiled resources"
    );
}

/// Hardware features implied by permissions must have `required="false"`, and fine location pairs with coarse.
#[test]
fn hardware_is_optional_and_fine_location_comes_with_coarse() {
    let script = read("scripts/build-android.sh");
    for needle in [
        "android.hardware.camera android.hardware.camera.autofocus",
        "android.hardware.microphone",
        "android.hardware.location android.hardware.location.gps",
        "<uses-feature android:name=\\\"$f\\\" android:required=\\\"false\\\" />",
        "android.permission.ACCESS_COARSE_LOCATION\\\" />",
    ] {
        assert!(script.contains(needle), "build-android.sh: `{needle}`");
    }
    let coarse = script
        .find("!= *android.permission.ACCESS_COARSE_LOCATION*")
        .expect("FINE without COARSE adds it");
    let fine = script[..coarse]
        .rfind("== *android.permission.ACCESS_FINE_LOCATION*")
        .expect("the FINE test");
    assert!(fine < coarse);

    let manifest = xml_code("scripts/android/AndroidManifest.xml");
    assert!(
        manifest.contains("<uses-feature android:name=\"android.hardware.wifi\" android:required=\"false\" />"),
        "CHANGE_WIFI_MULTICAST_STATE implies required Wi-Fi hardware: the template says it is optional"
    );
}
