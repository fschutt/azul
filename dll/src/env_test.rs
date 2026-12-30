use super::*;

/// What `getprop` prints: one `[name]: [value]` per line, the `debug.az.*` ones among others.
const LISTING: &str = "\
[dalvik.vm.heapsize]: [512m]
[debug.az.e2e]: [/data/local/tmp/x.json]
[debug.az.present]: [1]
[debug.az.empty]: []
[debug.az.]: [nothing]
[debug.az.env]: [AZ_LOG=debug; AZ_BACKEND = cpu ;broken;=novalue;AZ_X=a=b]
[debug.other]: [AZ_E2E]
not a property line
";

#[test]
fn the_properties_of_a_listing_become_variables() {
    let properties = AndroidProperties::from_listing(LISTING);
    assert_eq!(properties.named("AZ_E2E"), Some("/data/local/tmp/x.json"));
    assert_eq!(
        properties.named("AZ_PRESENT"),
        Some("1"),
        "the name of a property in capitals, behind AZ_"
    );
    assert_eq!(
        properties.named("AZ_EMPTY"),
        None,
        "an empty property is no value"
    );
    assert_eq!(properties.named("AZ_"), None, "the bare prefix names nothing");
    assert_eq!(properties.named("HEAPSIZE"), None, "other properties are not ours");
    assert_eq!(properties.named("AZ_OTHER"), None, "only debug.az.* counts");
}

#[test]
fn the_env_property_carries_pairs_and_skips_what_is_no_pair() {
    let properties = AndroidProperties::from_listing(LISTING);
    assert_eq!(properties.pair("AZ_LOG"), Some("debug"));
    assert_eq!(
        properties.pair("AZ_BACKEND"),
        Some("cpu"),
        "blanks around key and value are dropped"
    );
    assert_eq!(
        properties.pair("AZ_X"),
        Some("a=b"),
        "the value is everything after the first ="
    );
    assert_eq!(properties.pair("broken"), None, "a word with no = is skipped");
    assert_eq!(properties.pair(""), None, "an empty key is skipped");
    assert_eq!(properties.pairs.len(), 3);
}

#[test]
fn a_listing_without_our_properties_is_empty() {
    assert_eq!(
        AndroidProperties::from_listing("[ro.build.id]: [x]\n[debug.other]: [y]\n"),
        AndroidProperties::default()
    );
    assert_eq!(AndroidProperties::from_listing(""), AndroidProperties::default());
}

#[test]
fn the_reader_of_a_desktop_has_no_properties() {
    // `read` asks the system's property area on Android only
    if !cfg!(target_os = "android") {
        assert_eq!(AndroidProperties::read(), AndroidProperties::default());
    }
}

/// Property-area entries map to the same variables as `getprop` text output (bionic reader matches listing parser).
///
/// Mutation: wrong `debug.az.` prefix, env property parsed as named variable, or empty values kept.
#[test]
fn the_entries_of_the_property_area_become_variables_like_a_listing_does() {
    let entries = [
        ("dalvik.vm.heapsize", "512m"),
        ("debug.az.e2e", "/data/local/tmp/x.json"),
        ("debug.az.empty", ""),
        ("debug.az.", "nothing"),
        ("debug.az.env", "AZ_LOG=debug; AZ_BACKEND = cpu ;broken"),
    ];
    let properties = AndroidProperties::from_entries(entries);
    assert_eq!(properties.named("AZ_E2E"), Some("/data/local/tmp/x.json"));
    assert_eq!(properties.named("AZ_EMPTY"), None);
    assert_eq!(properties.named("AZ_"), None);
    assert_eq!(properties.pair("AZ_LOG"), Some("debug"));
    assert_eq!(properties.pair("AZ_BACKEND"), Some("cpu"));
    assert_eq!(
        AndroidProperties::from_listing(LISTING),
        AndroidProperties::from_entries(LISTING.lines().filter_map(split_property)),
        "a listing is its entries"
    );
}

/// Verifies `dll/src/env.rs` reads Android properties via bionic without spawning `getprop` subprocesses.
///
/// Mutation: calling `Command::new("getprop")` in the reader.
#[test]
fn the_reader_of_the_environment_spawns_no_process() {
    let source = include_str!("env.rs");
    let spawn = ["Command", "::new"].concat();
    assert!(
        !source.contains(&spawn),
        "dll/src/env.rs spawns a process: every reader of the environment would pay a fork and an exec on a phone"
    );
}

#[test]
fn a_name_nobody_sets_is_unset_and_the_pairs_override_what_the_process_has() {
    let env = ProcessEnv::with(AndroidProperties::from_listing(LISTING), Build::THIS);
    // the process has no variable of this name
    let never = "AZ_THE_ENV_TEST_NEVER_SETS_THIS";
    assert_eq!(env.var(never), None);
    assert!(!env.is_set(never));
    // `debug.az.e2e` supplies a default if `AZ_E2E` is unset in the process environment.
    match std::env::var("AZ_E2E") {
        Ok(real) => assert_eq!(env.var("AZ_E2E"), Some(real)),
        Err(_) => assert_eq!(env.var("AZ_E2E").as_deref(), Some("/data/local/tmp/x.json")),
    }
    // a pair overrides the process, as the `set_var` it replaces did
    let overriding = ProcessEnv::with(AndroidProperties::from_listing("[debug.az.env]: [PATH=/pair]\n"), Build::THIS);
    assert_eq!(overriding.var("PATH").as_deref(), Some("/pair"));
    assert_eq!(
        overriding.var_os("PATH"),
        Some(std::ffi::OsString::from("/pair"))
    );
    // the process overrides a named property
    let named = ProcessEnv::with(
        AndroidProperties {
            pairs: BTreeMap::new(),
            named: BTreeMap::from([(String::from("PATH"), String::from("/named"))]),
        },
        Build::THIS,
    );
    match std::env::var("PATH") {
        Ok(real) => assert_eq!(named.var("PATH"), Some(real)),
        Err(_) => assert_eq!(named.var("PATH").as_deref(), Some("/named")),
    }
}

/// The door: a phone's properties stand for the environment here, so that this test changes no variable of the test program.
#[test]
fn a_switch_for_developers_counts_in_az_dev_and_in_no_library_that_ships() {
    let env = |value: &str, build| {
        ProcessEnv::with(AndroidProperties::from_entries([("debug.az.env", value)]), build)
    };
    let asked = "AZ_DEV=dump-frame-dir=/tmp/frames hit-debug;AZ_SOUNDS=off";
    let developers = env(asked, Build::Scripted);
    assert_eq!(developers.var("AZ_DUMP_FRAME_DIR").as_deref(), Some("/tmp/frames"));
    assert_eq!(developers.var_os("AZ_DUMP_FRAME_DIR"), Some("/tmp/frames".into()));
    assert!(developers.is_set("AZ_HIT_DEBUG") && !developers.is_set("AZ_FOCUS_TRACE"));
    assert_eq!(developers.var("AZ_SOUNDS").as_deref(), Some("off"));

    let shipped = env(asked, Build::Shipped);
    assert_eq!(shipped.var("AZ_DUMP_FRAME_DIR"), None);
    assert!(!shipped.is_set("AZ_HIT_DEBUG"));
    assert_eq!(shipped.var("AZ_SOUNDS").as_deref(), Some("off"), "a choice of a person counts everywhere");

    // The name of a switch as a variable of its own has no effect in an app, and counts for a tool.
    let own = "AZ_DUMP_FRAME_DIR=/tmp/frames";
    for build in [Build::Scripted, Build::Shipped] {
        assert_eq!(env(own, build).var("AZ_DUMP_FRAME_DIR"), None, "{build:?}");
        assert!(!env(own, build).is_set("AZ_DUMP_FRAME_DIR"), "{build:?}");
    }
    let tool = ProcessEnv { switches: Switches::Tool, ..env(own, Build::Shipped) };
    assert_eq!(tool.var("AZ_DUMP_FRAME_DIR").as_deref(), Some("/tmp/frames"));
}

#[test]
fn the_reader_is_the_process_environment_on_a_desktop() {
    let env = ProcessEnv::new();
    assert_eq!(env.var("PATH"), std::env::var("PATH").ok());
    assert_eq!(env.var_os("PATH"), std::env::var_os("PATH"));
    assert!(
        !env.is_set("AZ_THE_ENV_TEST_NEVER_SETS_THIS"),
        "an unset variable is not set"
    );
}

/// `AppConfig::create` of the C API runs before `App::create`, so the words an app says in `start()`
/// (the title of its first document) come with the language of the system: the config carries it.
/// `App::create` discovers the whole style later and replaces it.
#[cfg(all(az_desktop, target_os = "linux"))]
#[test]
fn the_config_of_the_c_api_carries_the_language_of_the_system() {
    use azul_css::env::MapEnv;
    let language =
        |pairs: &[(&str, &str)]| {
            let env = pairs.iter().fold(MapEnv::new(), |env, (name, value)| env.with(name, value));
            app_config_with(&env).system_style.language.clone()
        };
    let german = language(&[("LANG", "de_DE.UTF-8")]);
    assert_eq!(german.id.as_str(), "de-DE");
    assert!(!german.is_rtl);
    assert_eq!(language(&[("LANGUAGE", "fr:de"), ("LANG", "de_DE.UTF-8")]).id.as_str(), "fr");
    assert_eq!(language(&[]).id.as_str(), "en-US", "an environment that names none is English");
    assert_eq!(language(&[("LANG", "C")]).id.as_str(), "en-US");
}

/// The Java shell of an Android app puts the phone's first language into the environment before the library loads, and
/// `AppConfig::create` reads it there: the words of `start()` (the load-time constructor, which comes before any JNI call of the Rust
/// side) are in the phone's language. What the framework reports is a BCP 47 tag, with the codes Java still uses.
#[test]
fn the_tag_the_android_shell_hands_over_is_the_language_of_the_start() {
    use azul_css::env::MapEnv;
    let language = |tag: Option<&str>| {
        let env = tag.iter().fold(MapEnv::new(), |env, tag| env.with(SYSTEM_LANGUAGE_VAR, tag));
        language_from_shell(&env).map(|language| language.id.as_str().to_string())
    };
    assert_eq!(language(Some("de-DE")).as_deref(), Some("de-DE"));
    assert_eq!(language(Some("de")).as_deref(), Some("de"));
    assert_eq!(language(Some("zh-Hans-CN")).as_deref(), Some("zh-Hans-CN"));
    assert_eq!(language(Some("sr-Latn-RS")).as_deref(), Some("sr-Latn-RS"));
    assert_eq!(language(Some("iw-IL")).as_deref(), Some("he-IL"), "the old code of Hebrew");
    assert_eq!(language(Some("in-ID")).as_deref(), Some("id-ID"), "the old code of Indonesian");
    assert_eq!(language(Some("de_DE")).as_deref(), Some("de-DE"), "a POSIX spelling is the same language");
    assert_eq!(language(Some("")), None, "an empty tag names no language");
    assert_eq!(language(Some("und")), None, "the undetermined language names none");
    assert_eq!(language(None), None, "a shell that handed none leaves the first window to tell it");
}

/// iOS lists the languages of the person in their order (`NSLocale.preferredLanguages`: `de-DE`, `en-GB`, `zh-Hans-CN`, or just `de`):
/// the first that names a language is the one of the start.
#[test]
fn the_first_language_of_the_iphone_list_is_the_language_of_the_start() {
    let first = |tags: &[&str]| first_language(tags, &[]).map(|language| language.id.as_str().to_string());
    assert_eq!(first(&["de-DE", "en-US"]).as_deref(), Some("de-DE"));
    assert_eq!(first(&["de", "en"]).as_deref(), Some("de"));
    assert_eq!(first(&["zh-Hans-CN", "en-US"]).as_deref(), Some("zh-Hans-CN"));
    assert_eq!(first(&["he-IL"]).as_deref(), Some("he-IL"));
    assert_eq!(first(&["und", "fr-FR"]).as_deref(), Some("fr-FR"), "an entry that names none is passed over");
    assert_eq!(first(&["", "pt-BR"]).as_deref(), Some("pt-BR"));
    assert_eq!(first(&[]), None, "a list with nothing in it names none");
    // The languages the app knows lend their direction; none known is left to right.
    let known = [azul_css::system::SystemLanguage::new("ar-EG", true)];
    let arabic = first_language(&["ar-EG", "en-US"], &known).expect("a language");
    assert!(arabic.is_rtl, "a known right-to-left language keeps its direction");
}

/// The Rust side reads what the Java side writes, and the phones' shells use the helpers above: the three ends are pinned in the source,
/// because a test binary on one host can build neither the Android shell nor the iOS one.
#[test]
fn both_phone_shells_hand_the_language_to_the_config_of_the_start() {
    let java = include_str!("../../scripts/android/AzulActivity.java");
    assert!(
        java.contains(&format!("\"{SYSTEM_LANGUAGE_VAR}\"")),
        "AzulActivity must put the phone's language in {SYSTEM_LANGUAGE_VAR}"
    );
    let set = java.find("prepareLanguage();").expect("onCreate calls prepareLanguage");
    let load = java.find("System.loadLibrary(lib)").expect("onCreate loads the library");
    assert!(set < load, "the language is in the environment BEFORE System.loadLibrary runs the library's constructor");
    let app = include_str!("desktop/app.rs");
    assert!(app.contains("crate::env::language_from_shell(env)"), "the Android arm of system_language_at_start reads the shell's tag");
    assert!(
        app.contains("shell2::ios::locale::language_at_start()"),
        "the iOS arm of system_language_at_start reads the phone's languages"
    );
    let ios = include_str!("desktop/shell2/ios/locale.rs");
    assert!(
        ios.contains("autoreleasepool(|| language_of_phone(&[]))"),
        "the iOS read before UIKit runs has its own autorelease pool"
    );
}
