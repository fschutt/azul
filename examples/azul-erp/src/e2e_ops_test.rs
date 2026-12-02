//! The scenario ops: what a step's arguments ask for, and what a reset leaves.

use azul::widgets::FormFactor;

use super::*;
use crate::fixtures_test::erp;

#[test]
fn the_form_a_step_names_is_the_form_and_anything_else_leaves_it_to_the_window() {
    assert_eq!(form_asked(r#"{"form":"phone"}"#), FormFactor::Phone);
    assert_eq!(form_asked(r#"{"form":"Desktop"}"#), FormFactor::Desktop);
    assert_eq!(form_asked(r#"{"form":"auto"}"#), FormFactor::Auto);
    assert_eq!(form_asked(r#"{"form":3}"#), FormFactor::Auto);
    assert_eq!(form_asked("{}"), FormFactor::Auto);
    assert_eq!(form_asked("not json"), FormFactor::Auto);
}

#[test]
fn a_step_that_opens_a_page_names_the_path_and_may_name_an_asset_by_its_number() {
    let s = erp();
    let (path, params) =
        open_asked(r#"{"path":"/assets/categories"}"#, &s.state.book).expect("a path");
    assert_eq!(path, "/assets/categories");
    assert!(params.is_empty());
    let first = s
        .state
        .book
        .asset_by_number("A-0003")
        .expect("the sample's third asset")
        .id
        .clone();
    let (path, params) = open_asked(
        r#"{"path":"/accounting/assets/:id","number":"A-0003"}"#,
        &s.state.book,
    )
    .expect("a path and an asset");
    assert_eq!(path, "/accounting/assets/:id");
    assert_eq!(params.get("id"), Some(&first));
    assert!(
        open_asked(r#"{"path":"/x","number":"Z-9999"}"#, &s.state.book).is_none(),
        "no such asset"
    );
    assert!(
        open_asked(r#"{"number":"A-0003"}"#, &s.state.book).is_none(),
        "no path"
    );
    assert!(open_asked("not json", &s.state.book).is_none());
}

#[test]
fn a_step_that_shows_a_tab_names_it_and_the_four_tabs_are_the_most() {
    assert_eq!(tab_asked(r#"{"index":0}"#), 0);
    assert_eq!(tab_asked(r#"{"index":2}"#), 2);
    assert_eq!(tab_asked(r#"{"index":3}"#), 3);
    assert_eq!(tab_asked(r#"{"index":99}"#), 3, "held to the last tab");
    assert_eq!(tab_asked(r#"{"index":-1}"#), 0);
    assert_eq!(tab_asked("{}"), 0);
}

#[test]
fn the_ops_are_described_for_list_app_ops() {
    let def: serde_json::Value =
        serde_json::from_str(&op_def(OP_RESET, "x", &serde_json::json!([]))).unwrap();
    assert_eq!(def["name"], OP_RESET);
    assert_eq!(def["args"], serde_json::json!([]));
}

#[test]
fn a_reset_deletes_every_record_file_and_leaves_a_first_start() {
    let mut s = erp();
    let keys = s.state.book.keys();
    assert!(keys.len() > 20, "{} records", keys.len());
    // what the sample wrote is written already
    let _ = s.state.queue.take();
    s.state.queue.finish(Vec::new());
    s.state.open("/assets/categories");
    s.preview_open = false;
    s.ribbon_tab = 2;
    s.fresh();
    assert_eq!(s.state.book.assets.len(), 0);
    assert_eq!(s.state.page, crate::app::HOME);
    assert_eq!(s.state.selected, None);
    assert!(s.preview_open && s.ribbon_tab == 0);
    assert_eq!(
        s.state.queue.pending(),
        keys.len(),
        "one deletion per record file"
    );
}
