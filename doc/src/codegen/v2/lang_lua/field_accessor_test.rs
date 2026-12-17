use super::super::config::CodegenConfig;
use super::*;

/// `azul.lua` for the real api.json, generated once.
fn azul_lua() -> &'static str {
    static OUT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    OUT.get_or_init(|| {
        generate(super::super::bug_classes::ir(), &CodegenConfig::c_header())
            .expect("lua codegen")
    })
}

/// The line that starts with `head` (after indentation).
fn line(head: &str) -> &'static str {
    azul_lua()
        .lines()
        .map(str::trim_start)
        .find(|l| l.starts_with(head))
        .unwrap_or_else(|| panic!("no line starts with `{}`", head))
}

/// A postlude helper: from `function <name>(` / `<name> = function(`
/// up to its closing top-level `end`.
fn helper(name: &str) -> &'static str {
    let out = azul_lua();
    let i = out
        .find(&format!("function {}(", name))
        .or_else(|| out.find(&format!("{} = function(", name)))
        .unwrap_or_else(|| panic!("helper {} is missing", name));
    let rest = &out[i..];
    &rest[..rest.find("\nend\n").unwrap_or(rest.len())]
}

#[test]
fn a_window_title_reads_as_a_lua_string_and_its_setter_releases_the_old_title() {
    let get = line("function FullWindowState_methods:get_title()");
    assert!(get.contains("azul._read_string(self.title)"), "{}", get);
    let set = line("function FullWindowState_methods:set_title(v)");
    assert!(set.contains("azul._set_field(self, 'title', 'AzString', v)"), "{}", set);
    let sf = helper("azul._set_field");
    assert!(sf.contains("C[del](struct[k])"), "the old value is released:\n{}", sf);
    assert!(!helper("azul._read_string").contains("_delete"), "reading never frees");
}

#[test]
fn a_value_moved_into_a_field_is_deep_copied_never_aliased() {
    let take = helper("azul._take");
    assert!(take.contains("C[clone](v)"), "{}", take);
    let set = line("function WindowCreateOptions_methods:set_window_state(v)");
    assert!(set.contains("'AzFullWindowState'"), "{}", set);
    let get = line("function WindowCreateOptions_methods:get_window_state()");
    assert!(get.contains("C.AzFullWindowState_clone(self.window_state)"), "{}", get);
    assert!(get.contains("ffi.gc("), "the copy is owned by the caller:\n{}", get);
}

#[test]
fn apply_opts_knows_each_field_type_and_releases_the_old_value() {
    let with = line("function WindowCreateOptions_methods:with(opts)");
    assert!(with.contains("azul._apply_opts(self, opts, 'AzWindowCreateOptions')"), "{}", with);
    let apply = helper("azul._apply_opts");
    assert!(apply.contains("azul._set_field(struct, k, ftn, v)"), "{}", apply);
    let ft = line("azul._az_ft.AzFullWindowState = {");
    assert!(ft.contains("title = 'AzString'"), "{}", ft);
    assert!(ft.contains("size = 'AzWindowSize'"), "{}", ft);
    assert!(!ft.contains("layout_callback"), "callbacks are not plain fields:\n{}", ft);
    let wco = line("azul._az_ft.AzWindowCreateOptions = {");
    assert!(wco.contains("window_state = 'AzFullWindowState'"), "{}", wco);
}

#[test]
fn a_bool_field_has_typed_accessors() {
    assert!(line("function CheckBoxState_methods:set_checked(v)").contains("self.checked = v"));
    assert!(line("function CheckBoxState_methods:get_checked()").contains("self.checked"));
}

#[test]
fn a_field_whose_getter_name_is_an_api_method_is_still_settable() {
    let set = line("function TextInputState_methods:set_text(v)");
    assert!(set.contains("'AzU32Vec'"), "{}", set);
    let get = line("function TextInputState_methods:get_text(");
    assert!(get.contains("AzTextInputState_getText"), "the api method wins:\n{}", get);
}

/// LuaJIT allows 65 536 constants per function. The registries of every
/// C declaration and every by-reference route hold ~30 000 strings; in
/// the main chunk, next to the wrapper layer's, they overflowed it and
/// `require('azul')` failed with "main function has more than 65536
/// constants". Each is built in a function of its own.
#[test]
fn the_big_registries_are_built_in_functions_of_their_own() {
    for name in ["__az_cb_typedefs", "__az_fn_decls", "__az_fn_meta"] {
        let def = line(&format!("local {} = ", name));
        assert!(
            def.ends_with("(function() return {"),
            "{} is built in the main chunk: {}",
            name,
            def
        );
    }
}

/// The `pcall(fn, ...)` line of one callback kind's invoker.
fn call_of(kind: &str) -> &'static str {
    let out = azul_lua();
    let head = format!("ffi.cast('Az{kind}Invoker', function(");
    let at = out.find(&head).unwrap_or_else(|| panic!("{kind} has no invoker"));
    let rest = &out[at..];
    let call = &rest[rest.find("pcall(fn").expect("the invoker calls fn")..];
    &call[..call.find('\n').expect("the call ends its line")]
}

#[test]
fn a_callback_argument_without_a_deep_copy_is_cast_to_a_mutable_pointer() {
    let call = call_of("CheckBoxOnToggleCallback");
    let info = "ffi.cast('AzCallbackInfo*', _arg1)";
    let state = "ffi.cast('AzCheckBoxState*', _arg2)";
    let want = format!("pcall(fn, azul._refany_unwrap(_arg0), {info}, {state})");
    assert_eq!(call, want);
}

#[test]
fn a_callback_argument_with_a_deep_copy_is_an_owned_clone_the_callback_may_consume() {
    let call = call_of("MapMountCallback");
    let setup = "ffi.gc(C.AzMapSetup_clone(_arg2), C.AzMapSetup_delete)";
    assert!(call.ends_with(&format!("{setup})")), "{}", call);
}

#[test]
fn an_option_field_takes_its_payload_in_a_with_table() {
    let types = line("azul._az_ft.AzWindowCreateOptions");
    assert!(types.contains("create_callback = 'AzOptionCallback'"), "{}", types);
    let option = line("azul._az_opt.AzOptionCallback");
    assert!(option.ends_with("= 'identity'"), "{}", option);
    let text = line("azul._az_opt.AzOptionString");
    assert!(text.ends_with("= 'string'"), "{}", text);
    let set = helper("azul._set_field");
    assert!(set.contains("azul._opt_in(tn, v, map)"), "{}", set);
}
