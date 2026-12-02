//! The words of the engine's own widgets (the names of the window controls): a control declares a KEY as its name, and the
//! accessibility tree says it in the window's language - with the app's own message when the app registered one for the id,
//! with the engine's English or German word when it did not (an app that registers no resource at all included), never as the key.
#![cfg(feature = "a11y")]

use azul_core::{
    dom::{AccessibilityInfo, AccessibilityRole, Dom, TabIndex},
    geom::LogicalSize,
    resources::RendererResources,
    styled_dom::StyledDom,
};
use azul_css::AzString;
use azul_layout::{
    callbacks::ExternalSystemCallbacks, window::LayoutWindow, window_state::FullWindowState,
};
use rust_fontconfig::FcFontCache;

fn lay_out(lw: &mut LayoutWindow, mut dom: Dom) -> accesskit::TreeUpdate {
    let styled_dom = StyledDom::create(&mut dom, azul_css::css::Css::empty());
    let mut ws = FullWindowState::default();
    ws.size.dimensions = LogicalSize::new(400.0, 300.0);
    lw.current_window_state = ws.clone();
    let mut dbg = Some(Vec::new());
    lw.layout_and_generate_display_list(
        styled_dom,
        &ws,
        &RendererResources::default(),
        &ExternalSystemCallbacks::rust_internal(),
        &mut dbg,
    )
    .unwrap();
    lw.update_a11y_tree();
    lw.a11y_manager.full_tree()
}

/// A push button whose name is the key `key`, as the title bar's window controls declare theirs.
fn control(key: &str) -> Dom {
    Dom::create_div()
        .with_tab_index(TabIndex::Auto)
        .with_accessibility_info(AccessibilityInfo {
            role: AccessibilityRole::PushButton,
            accessibility_name: Some(AzString::tr(key)).into(),
            ..AccessibilityInfo::default()
        })
}

/// The names of the buttons of the tree.
fn button_names(update: &accesskit::TreeUpdate) -> Vec<String> {
    update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == accesskit::Role::Button)
        .filter_map(|(_, n)| n.label().map(str::to_string))
        .collect()
}

fn named_by(key: &str, language: &str) -> Vec<String> {
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    let _ = lw.set_locale(language);
    button_names(&lay_out(&mut lw, Dom::create_body().with_child(control(key))))
}

#[test]
fn a_window_without_resources_says_the_engines_english_word_never_the_key() {
    assert_eq!(named_by("azul-csd-close", "en-US"), vec!["Close".to_string()]);
    assert_eq!(named_by("azul-csd-minimize", "en-US"), vec!["Minimize".to_string()]);
    // a language the engine has no word in: English
    assert_eq!(named_by("azul-csd-close", "fr-FR"), vec!["Close".to_string()]);
}

#[test]
fn a_german_window_says_the_german_word() {
    assert_eq!(named_by("azul-csd-close", "de-DE"), vec!["Schlie\u{00DF}en".to_string()]);
    assert_eq!(named_by("azul-csd-minimize", "de"), vec!["Minimieren".to_string()]);
}

#[test]
fn a_key_nobody_has_a_word_for_is_said_as_it_is() {
    assert_eq!(named_by("kit-nothing-says-this", "de-DE"), vec!["kit-nothing-says-this".to_string()]);
}

/// The app's own message of the same id wins over the engine's word; an id the app does not define keeps the engine's.
#[cfg(feature = "fluent")]
#[test]
fn an_apps_own_message_of_the_same_id_wins() {
    use azul_core::{
        resources::AppConfig,
        window::{AzStringPair, StringPairVec},
    };

    let mut config = AppConfig::default();
    config.fluent_locales = StringPairVec::from_vec(vec![
        AzStringPair::create("en".into(), "azul-csd-close = Shut\n".into()),
        AzStringPair::create("de".into(), "azul-csd-close = Zumachen\n".into()),
    ]);
    let mut lw = LayoutWindow::new(FcFontCache::build()).unwrap();
    lw.set_app_localization(&config);
    let _ = lw.set_locale("de-DE");
    let dom = Dom::create_body()
        .with_child(control("azul-csd-close"))
        .with_child(control("azul-csd-minimize"));
    let mut names = button_names(&lay_out(&mut lw, dom));
    names.sort();
    assert_eq!(names, vec!["Minimieren".to_string(), "Zumachen".to_string()]);

    let _ = lw.set_locale("en-US");
    let dom = Dom::create_body()
        .with_child(control("azul-csd-close"))
        .with_child(control("azul-csd-minimize"));
    let mut names = button_names(&lay_out(&mut lw, dom));
    names.sort();
    assert_eq!(names, vec!["Minimize".to_string(), "Shut".to_string()]);
}
