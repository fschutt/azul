//! What the Haskell binding offers for the file list and the file tree of the widgets program: a
//! struct that owns heap memory and is only its fields (`ListViewRow`) is built from its field
//! values, and a callback receives a flag as a Haskell `Bool` after the other arguments.

/// `Azul.Internal.Api.Widgets` as `codegen all` wrote it.
fn widgets_api() -> String {
    super::super::bug_classes::generated("haskell/src/Azul/Internal/Api/Widgets.hs")
}

/// `Azul.Internal.Callbacks` as `codegen all` wrote it.
fn callbacks() -> String {
    super::super::bug_classes::generated("haskell/src/Azul/Internal/Callbacks.hs")
}

/// The definition of `name`: from its signature line to the next blank line.
fn definition(out: &str, name: &str) -> String {
    let head = format!("\n{} ::", name);
    let start = out
        .find(&head)
        .unwrap_or_else(|| panic!("{} is not generated", name));
    let rest = &out[start + 1..];
    rest[..rest.find("\n\n").unwrap_or(rest.len())].to_string()
}

/// The line of `out` that starts with `head`.
fn line_of(out: &str, head: &str) -> String {
    let start = out
        .find(head)
        .unwrap_or_else(|| panic!("no line starts with {}", head));
    let rest = &out[start..];
    rest[..rest.find('\n').unwrap_or(rest.len())].to_string()
}

#[test]
fn a_struct_that_owns_heap_memory_builds_from_its_field_values_and_takes_them_over() {
    let out = widgets_api();
    let create = definition(&out, "listViewRowCreate");
    let head = "listViewRowCreate :: DomVec -> (Maybe PixelValueNoPercent) -> IO ListViewRow";
    assert!(create.starts_with(head), "{}", create);
    assert!(create.contains("listViewRowCreate a0 a1 = do"), "{}", create);
    assert!(create.contains("self <- allocListViewRow"), "{}", create);
    assert!(create.contains("moveDomVec a0 $ \\__vp -> withListViewRow self $ \\p -> do"), "{}", create);
    assert!(create.contains("T.c_az_hs_offsetof_listViewRow_cells"), "{}", create);
    assert!(create.contains("withMaybeArg T.OptionPixelValueNoPercent_None"), "{}", create);
    assert!(create.contains("T.c_az_hs_offsetof_listViewRow_height"), "{}", create);
    assert!(create.trim_end().ends_with("pure self"), "{}", create);
}

#[test]
fn a_fresh_record_has_no_old_field_value_to_release() {
    let out = widgets_api();
    let create = definition(&out, "listViewRowCreate");
    assert!(!create.contains("FFI.c_AzDomVec_delete"), "{}", create);
    let set = definition(&out, "listViewRowSetCells");
    assert!(set.contains("FFI.c_AzDomVec_delete __fp"), "{}", set);
}

#[test]
fn the_class_module_exports_the_build_under_its_short_name() {
    let module = super::super::bug_classes::generated("haskell/src/Azul/ListViewRow.hs");
    assert!(module.contains("\n    , create\n"), "{}", module);
    assert!(module.contains("\ncreate = I.listViewRowCreate\n"), "{}", module);
}

#[test]
fn a_struct_with_a_create_of_its_own_keeps_it() {
    let out = widgets_api();
    assert_eq!(out.matches("\ntreeViewNodeCreate ::").count(), 1);
    assert!(out.contains("\ntreeViewNodeCreate :: String -> IO TreeViewNode"));
}

#[test]
fn a_callback_receives_its_flag_as_a_haskell_bool_after_the_other_arguments() {
    let out = callbacks();
    let closure = line_of(&out, "type TreeViewOnNodeToggleCallbackFn = ");
    assert_eq!(
        closure,
        "type TreeViewOnNodeToggleCallbackFn = RefAny -> CallbackInfo -> CSize -> Bool -> IO T.Update"
    );
    let invoke = definition(&out, "azulInvokeTreeViewOnNodeToggleCallback");
    assert!(invoke.contains("v2 <- peek p2"), "{}", invoke);
    assert!(invoke.contains("v3 <- toBool <$> (peek p3 :: IO CBool)"), "{}", invoke);
    let model = "instance Typeable a => TreeViewOnNodeToggleCallbackHandler \
                 (a -> CallbackInfo -> CSize -> Bool -> (a, T.Update)) where";
    assert!(out.contains(model), "no model form of the toggle callback");
}

#[test]
fn a_callback_receives_two_arguments_after_the_info() {
    let out = callbacks();
    let closure = line_of(&out, "type ListViewOnRowClickCallbackFn = ");
    assert_eq!(
        closure,
        "type ListViewOnRowClickCallbackFn = RefAny -> CallbackInfo -> ListViewState -> CSize -> IO T.Update"
    );
    let model = "instance Typeable a => ListViewOnRowClickCallbackHandler \
                 (a -> CallbackInfo -> ListViewState -> CSize -> (a, T.Update)) where";
    assert!(out.contains(model), "no model form of the row click callback");
}
