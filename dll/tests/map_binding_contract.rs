//! Verifies `api.json` binds `MapWidget::dom()` to `unified::map::map_widget_dom` rather than
//! `azul_layout::widgets::map::MapWidget::dom()`'s placeholder.
//!
//! Because the MVT/Mercator dependencies (`mvt-reader`, `geo-types`, `proj4rs`, `geojson`) live
//! in `azul-dll` to avoid bloating mobile/layout builds, the FFI binding must route through
//! `azul-dll` so tiles actually fetch and render.

const API_JSON: &str = include_str!("../../api.json");

/// Find the `fn_body` of `MapWidget.dom` without a JSON dependency: locate the
/// `"MapWidget"` block, then the `"dom"` key inside it, then its `fn_body`.
fn map_widget_dom_fn_body() -> String {
    let mw = API_JSON
        .find("\"MapWidget\"")
        .expect("api.json must define MapWidget");
    let block = &API_JSON[mw..];
    let dom_at = block
        .find("\"dom\": {")
        .expect("MapWidget must expose a `dom` function");
    let after = &block[dom_at..];
    let body_at = after
        .find("\"fn_body\"")
        .expect("MapWidget.dom must declare a fn_body");
    let tail = &after[body_at..];
    let open = tail[tail.find(':').expect("fn_body must have a value") + 1..].trim_start();
    let quoted = open
        .strip_prefix('"')
        .expect("fn_body must be a JSON string");
    let end = quoted.find('"').expect("unterminated fn_body");
    quoted[..end].to_string()
}

#[test]
fn ffi_map_dom_is_wired_to_the_tile_fetch_worker() {
    let body = map_widget_dom_fn_body();

    assert!(
        body.contains("map_widget_dom"),
        "api.json binds MapWidget::dom() to `{body}`, which does not go through map_widget_dom. \
         If this is `object.dom()` it is the azul-layout PLACEHOLDER: the map will pan and never \
         paint a tile, on every desktop platform, with no error anywhere. Reproduce with:\n  \
         AZ_DEV=map-debug AZ_BACKEND=headless ./azul-maps\n  -> `spawn_pending: ABORT - no \
         fetch_callback on the cache`"
    );

    assert!(
        !body.contains("object.dom()"),
        "MapWidget::dom() must not call the placeholder directly, got `{body}`"
    );
}

#[test]
fn the_wiring_function_still_exists_under_the_name_api_json_calls() {
    // A Rust rename with a stale api.json fails the build; this pins the unified module path
    // so changing api.json back to object.dom() is caught.
    let body = map_widget_dom_fn_body();
    assert!(
        body.contains("unified::map::map_widget_dom"),
        "expected the unified module path so wasm and desktop share one entry point, got `{body}`"
    );
}

/// Ensures `*_widget_dom` wiring functions in `azul-dll` (`map_widget_dom`, `video_widget_dom`)
/// remain bound in `api.json` rather than bypassed via `object.dom()`.
///
/// `camera`, `screencapture`, and `microphone` start their workers inside `azul-layout`, so
/// `object.dom()` is intentional for them.
#[test]
fn every_dll_side_wiring_function_is_reachable_from_api_json() {
    // (widget type in api.json, the wiring fn its `dom` must route through)
    const WIRED: &[(&str, &str)] = &[
        ("MapWidget", "map_widget_dom"),
        ("VideoWidget", "video_widget_dom"),
    ];

    for (widget, wiring_fn) in WIRED {
        let at = API_JSON
            .find(&alloc_fmt(widget))
            .unwrap_or_else(|| panic!("api.json must define {widget}"));
        let block = &API_JSON[at..];
        let dom_at = block
            .find("\"dom\": {")
            .unwrap_or_else(|| panic!("{widget} must expose `dom`"));
        let tail = &block[dom_at..];
        let body_at = tail
            .find("\"fn_body\"")
            .unwrap_or_else(|| panic!("{widget}.dom must declare a fn_body"));
        let rest = &tail[body_at..];
        let open = rest[rest.find(':').unwrap() + 1..].trim_start();
        let quoted = open.strip_prefix('"').expect("fn_body must be a string");
        let end = quoted.find('"').expect("unterminated fn_body");
        let body = &quoted[..end];

        assert!(
            body.contains(wiring_fn),
            "{widget}.dom is bound to `{body}`, which bypasses {wiring_fn}. That function exists \
             precisely because the worker cannot live in azul-layout, and binding past it ships a \
             widget that renders but never receives data — silently, with no error on any \
             platform."
        );
    }
}

fn alloc_fmt(widget: &str) -> String {
    let mut s = String::with_capacity(widget.len() + 2);
    s.push('"');
    s.push_str(widget);
    s.push('"');
    s
}
