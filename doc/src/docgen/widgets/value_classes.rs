// The classes of api.json that a widget takes as an argument and the page builds from XML:
// the structs of the `widgets` module, the configs of the camera, screen, video and audio
// widgets, and the pair of texts of a list of rows (`StringPair`).
//
// This file is read twice: `doc/build.rs` includes it to choose the dispatch arms of the
// evaluator, and the catalog includes it to choose the XML elements. Both must agree, which is
// why the list is in one place.

/// The api.json modules whose structs with a constructor the page builds from XML.
pub const VALUE_MODULES: &[&str] = &["widgets", "camera", "video", "audio", "screen"];

/// Single classes of other modules that the page builds from XML.
pub const VALUE_CLASSES: &[&str] = &["StringPair"];

/// `true` if the page builds the struct `class` of the api.json module `module` from XML.
pub fn is_value_class(module: &str, class: &str) -> bool {
    VALUE_MODULES.contains(&module) || VALUE_CLASSES.contains(&class)
}
