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
