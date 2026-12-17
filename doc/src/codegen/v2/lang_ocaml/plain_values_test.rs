//! A record that owns heap memory and is only its fields builds from its field values
//! (`ListViewRow.create ~cells ~height`), and a callback with a flag and a number after its info
//! receives them as the pointers it is lent.

/// `azul_api_widgets.ml` as `codegen all` wrote it.
fn widgets_ml() -> String {
    super::super::bug_classes::generated("ocaml/azul_api_widgets.ml")
}

/// `azul_api_widgets.mli` as `codegen all` wrote it.
fn widgets_mli() -> String {
    super::super::bug_classes::generated("ocaml/azul_api_widgets.mli")
}

/// `azul_managed.ml` as `codegen all` wrote it.
fn managed_ml() -> String {
    super::super::bug_classes::generated("ocaml/azul_managed.ml")
}

/// The text of `module <name> <opening>` up to its closing `end` line.
fn module_text(out: &str, name: &str, opening: &str) -> String {
    let head = format!("\nmodule {} {}\n", name, opening);
    let start = out
        .find(&head)
        .unwrap_or_else(|| panic!("module {} is not generated", name));
    let rest = &out[start + 1..];
    rest[..rest.find("\nend\n").expect("the module ends")].to_string()
}

fn before(hay: &str, a: &str, b: &str) -> bool {
    match (hay.find(a), hay.find(b)) {
        (Some(x), Some(y)) => x < y,
        _ => false,
    }
}

#[test]
fn a_record_that_owns_heap_memory_builds_from_its_field_values_in_the_interface() {
    let module = module_text(&widgets_mli(), "ListViewRow", ": sig");
    let create = "val create : cells:dom_vec -> \
                  height:az_pixel_value_no_percent Ctypes.structure option -> t";
    assert!(module.contains(create), "{}", module);
    assert_eq!(module.matches("val create :").count(), 1, "{}", module);
}

#[test]
fn a_record_takes_the_values_it_was_given_over_and_is_armed_last() {
    let module = module_text(&widgets_ml(), "ListViewRow", "= struct");
    let head = "let create ~(cells : dom_vec) ~(height : \
                az_pixel_value_no_percent Ctypes.structure option) : t =";
    assert!(module.contains(head), "{}", module);
    let check = "if cells.disposed then invalid_arg \
                 \"ListViewRow.create: cells was already consumed\";";
    let make = "let __r = Ctypes.make az_list_view_row in";
    let cells = "Ctypes.setf __r az_list_view_row_field_cells cells.raw;";
    let consumed = "cells.disposed <- true;";
    let height = "Ctypes.setf __r az_list_view_row_field_height (match height with None -> ";
    let arm = "make_list_view_row __r";
    assert!(before(&module, check, make), "{}", module);
    assert!(before(&module, make, cells), "{}", module);
    assert!(before(&module, cells, consumed), "{}", module);
    assert!(before(&module, consumed, height), "{}", module);
    assert!(before(&module, height, arm), "{}", module);
    assert!(module.contains("Some __v -> azOptionPixelValueNoPercent_some __v"), "{}", module);
}

#[test]
fn a_class_with_a_create_of_its_own_keeps_it() {
    let module = module_text(&widgets_mli(), "TreeViewNode", ": sig");
    assert_eq!(module.matches("val create :").count(), 1, "{}", module);
    assert!(module.contains("val create : ?child:tree_view_node"), "{}", module);
    let module = module_text(&widgets_ml(), "TreeViewNode", "= struct");
    assert_eq!(module.matches("let create ").count(), 1, "{}", module);
}

#[test]
fn a_record_with_a_field_ocaml_cannot_supply_gets_no_create_from_its_fields() {
    let window = super::super::bug_classes::generated("ocaml/azul_api_window.mli");
    let module = module_text(&window, "FullWindowState", ": sig");
    assert!(!module.contains("val create :"), "{}", module);
}

#[test]
fn a_callback_with_a_number_and_a_flag_after_its_info_receives_both_as_pointers() {
    let mli = widgets_mli();
    let tree = module_text(&mli, "TreeView", ": sig");
    let callback = "(ref_any -> az_callback_info Ctypes.structure -> \
                    unit Ctypes.ptr -> unit Ctypes.ptr -> Update.t)";
    let setter = format!("val with_on_node_toggle : t -> ref_any -> {} -> t", callback);
    assert!(tree.contains(&setter), "{}", tree);
    let managed = managed_ml();
    let typ = "let _az_tree_view_on_node_toggle_callback_invoker_typ = \
               Foreign.funptr ~thread_registration:true (uint64_t @-> (ptr void) @-> \
               (ptr void) @-> (ptr void) @-> (ptr void) @-> (ptr void) @-> returning void)";
    assert!(managed.contains(typ));
    let call = "(Ctypes.from_voidp az_callback_info arg1) arg2 arg3 in";
    assert!(managed.contains(call));
}

#[test]
fn a_callback_with_a_row_state_and_a_number_receives_the_state_as_a_borrowed_record() {
    let mli = widgets_mli();
    let list = module_text(&mli, "ListView", ": sig");
    let callback = "(ref_any -> az_callback_info Ctypes.structure -> \
                    list_view_state -> unit Ctypes.ptr -> Update.t)";
    let setter = format!("val with_on_row_click : t -> ref_any -> {} -> t", callback);
    assert!(list.contains(&setter), "{}", list);
    let ml = module_text(&widgets_ml(), "ListView", "= struct");
    let adapter = "{ raw = Ctypes.(!@) __a2; disposed = true } : list_view_state";
    assert!(ml.contains(adapter), "{}", ml);
}
