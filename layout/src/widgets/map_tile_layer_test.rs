//! The constructor of `MapTileLayer`.
//!
//! Not compiled by the author (house rule).

use super::*;

#[test]
fn the_constructor_is_the_default_layer_with_its_attribution() {
    let layer = MapTileLayer::new();
    assert_eq!(layer, MapTileLayer::default());
    assert!(layer.url_template.as_str().contains("{z}"));
    assert!(!layer.attribution.as_str().is_empty());
}
