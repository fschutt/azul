use super::super::config::CodegenConfig;
use super::*;

/// `azul.rb` for the real api.json, generated once.
fn azul_rb() -> &'static str {
    static OUT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    OUT.get_or_init(|| {
        generate(super::super::bug_classes::ir(), &CodegenConfig::c_header())
            .expect("ruby codegen")
    })
}

/// The body of the idiomatic `class <name>` (up to its `end # class`).
fn class_body(name: &str) -> &'static str {
    let out = azul_rb();
    let head = format!("\n  class {}\n", name);
    let start = out
        .find(&head)
        .unwrap_or_else(|| panic!("class {} is not generated", name));
    let end_marker = format!("end # class {}", name);
    let end = out[start..].find(&end_marker).expect("class end") + start;
    &out[start..end]
}

/// The `def <name>` method of `body`, up to the next blank line.
fn method<'a>(body: &'a str, def: &str) -> &'a str {
    let head = format!("def {}\n", def);
    let alt = format!("def {}(", def);
    let i = body
        .find(&head)
        .or_else(|| body.find(&alt))
        .unwrap_or_else(|| panic!("`def {}` is missing in:\n{}", def, body));
    let rest = &body[i..];
    &rest[..rest.find("\n\n").unwrap_or(rest.len())]
}

/// The module-level `def self.<name>` helper in `module Azul`.
fn helper(name: &str) -> &'static str {
    let out = azul_rb();
    let head = format!("def self.{}(", name);
    let i = out
        .find(&head)
        .unwrap_or_else(|| panic!("helper {} is missing", name));
    let rest = &out[i..];
    &rest[..rest.find("\n\n").unwrap_or(rest.len())]
}

#[test]
fn a_window_title_reads_as_a_ruby_string_and_its_setter_releases_the_old_title() {
    let body = class_body("FullWindowState");
    let get = method(body, "title");
    assert!(get.contains("Azul._read_string("), "decoded, never consumed:\n{}", get);
    let set = method(body, "title=");
    assert!(set.contains("Native.az_string_delete("), "the old title is released:\n{}", set);
    assert!(set.contains("Azul._az_string(value)"), "a Ruby String is copied in:\n{}", set);
    assert!(set.contains("Azul._own(value)"), "an Azul::String is moved in:\n{}", set);
    let rd = helper("_read_string");
    assert!(!rd.contains("_delete"), "reading must not free the field:\n{}", rd);
}

#[test]
fn the_window_state_of_create_options_is_a_live_view_and_its_setter_moves_the_value_in() {
    let body = class_body("WindowCreateOptions");
    let get = method(body, "window_state");
    assert!(
        get.contains("Azul._view(FullWindowState, self, :window_state)"),
        "nested writes must reach the options:\n{}",
        get
    );
    let set = method(body, "window_state=");
    assert!(set.contains("Azul._own(value)"), "{}", set);
    assert!(set.contains("Native.az_full_window_state_delete("), "{}", set);
    assert!(set.contains("Azul._consume(value)"), "{}", set);
    // The size path: FullWindowState.size -> WindowSize.dimensions.
    let size = method(class_body("FullWindowState"), "size");
    assert!(size.contains("Azul._view(WindowSize, self, :size)"), "{}", size);
}

#[test]
fn a_bool_field_of_a_wrapped_struct_reads_and_writes_in_place() {
    let body = class_body("CheckBoxState");
    assert!(method(body, "checked").contains("[:checked]"), "{}", body);
    let set = method(body, "checked=");
    assert!(set.contains("[:checked] = value"), "{}", set);
    assert!(!set.contains("_delete"), "a bool owns no bytes:\n{}", set);
}

#[test]
fn a_field_whose_getter_name_is_an_api_method_is_still_settable() {
    let body = class_body("TextInputState");
    assert!(body.contains("def get_text"), "{}", body);
    let set = method(body, "text=");
    assert!(set.contains("Native.az_u32_vec_delete("), "{}", set);
}

#[test]
fn a_borrowed_view_has_no_finalizer_and_is_never_consumed() {
    let view = helper("_view");
    assert!(view.contains(".allocate"), "a view skips initialize (no finalizer):\n{}", view);
    assert!(!view.contains("define_finalizer"), "{}", view);
    let consume = helper("_consume");
    assert!(consume.contains("@az_owner"), "a view is not consumed:\n{}", consume);
    let own = helper("_own");
    assert!(own.contains("@az_owner"), "a view is deep-copied before a move:\n{}", own);
}

#[test]
fn apply_opts_releases_the_old_value_and_consumes_the_wrapper_it_moves_in() {
    let apply = helper("_apply_opts");
    assert!(apply.contains("_own(value)"), "{}", apply);
    assert!(apply.contains("_consume(value)"), "{}", apply);
    assert!(apply.contains("FIELD_DELETE"), "the old value is released:\n{}", apply);
    assert!(azul_rb().contains("'AzString' => :az_string_delete,"));
}

/// Ruby 3.4 reserves `_1` .. `_9` for numbered block parameters, so
/// `def _1` is a syntax error that stops the whole file from loading. A
/// tuple struct's fields are named so; their accessors are not.
#[test]
fn no_accessor_is_named_like_a_numbered_block_parameter() {
    let numbered: Vec<&str> = azul_rb()
        .lines()
        .map(str::trim_start)
        .filter(|l| {
            let Some(name) = l.strip_prefix("def ") else {
                return false;
            };
            let b = name.as_bytes();
            b.len() >= 2
                && b[0] == b'_'
                && (b'1'..=b'9').contains(&b[1])
                && b.get(2).is_none_or(|c| matches!(c, b'=' | b'(' | b' '))
        })
        .collect();
    assert!(numbered.is_empty(), "{:?}", numbered);
}

#[test]
fn a_wrapper_moved_into_a_call_goes_through_own() {
    let run = method(class_body("App"), "run");
    assert!(run.contains("Native.az_app_run(@ptr, Azul._own(root_window))"), "{}", run);
}

/// The text the generator emits for one callback kind: its invoker block, up to the pin.
fn invoker(kind: &str) -> &'static str {
    let out = azul_rb();
    let head = format!("# {} invoker\n", kind);
    let start = out.find(&head).unwrap_or_else(|| panic!("{} has no invoker", kind));
    let rest = &out[start..];
    &rest[..rest.find("@_live_pins <<").expect("the invoker is pinned")]
}

#[test]
fn a_callback_argument_without_a_deep_copy_reaches_the_callable_as_a_borrowed_view() {
    let toggle = invoker("CheckBoxOnToggleCallback");
    let view = |ty: &str, i: usize| {
        format!("unwrapped_args << Azul._borrow(Azul::{ty}, Native::Az{ty}, ptr_args[{i}])")
    };
    let state = view("CheckBoxState", 2);
    assert!(toggle.contains(&state), "the state is a view of engine memory:\n{toggle}");
    let info = view("CallbackInfo", 1);
    assert!(toggle.contains(&info), "{toggle}");
    let borrow = helper("_borrow");
    assert!(borrow.contains(".allocate"), "a view skips initialize (no finalizer):\n{borrow}");
    assert!(!borrow.contains("define_finalizer"), "{borrow}");
}

#[test]
fn a_callback_argument_with_a_deep_copy_reaches_the_callable_as_an_owned_clone() {
    let mount = invoker("MapMountCallback");
    let setup = "unwrapped_args << Azul::MapSetup.new(Native.az_map_setup_clone(ptr_args[2]))";
    assert!(mount.contains(setup), "the setup is a clone the callable may move on:\n{mount}");
    let data = "unwrapped_args << Azul::RefAny.unwrap(ptr_args[0])";
    assert!(mount.contains(data), "the data argument is still the Ruby value:\n{mount}");
}

/// The `attach_function` lines of `Native`, one per entry.
fn attach_lines() -> impl Iterator<Item = &'static str> {
    azul_rb()
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("attach_function :"))
}

#[test]
fn a_scroll_delta_comes_back_through_the_byref_twin_into_a_struct_ruby_allocated() {
    let out = azul_rb();
    let twin = "attach_function :az_callback_info_get_scroll_delta_byref, \
                :AzCallbackInfo_getScrollDeltaByref, \
                [:pointer, :pointer, :pointer, :pointer], :void, blocking: true";
    assert!(out.contains(twin), "the twin takes the out-pointer, self, DomId, NodeId");
    let head = "def self.az_callback_info_get_scroll_delta(a0, a1, a2)\n";
    let i = out.find(head).expect("the shim keeps the original name and arity");
    let shim = &out[i..out[i..].find("\n    end\n").map_or(out.len(), |e| i + e)];
    assert!(shim.contains("out = AzOptionLogicalPosition.new"), "{shim}");
    assert!(
        shim.contains("az_callback_info_get_scroll_delta_byref(out, a0, a1, a2)"),
        "{shim}"
    );
    assert!(
        !attach_lines().any(|l| l.contains(":AzCallbackInfo_getScrollDelta,")),
        "the by-value symbol is no longer attached"
    );
}

#[test]
fn no_function_returns_a_struct_or_tagged_union_by_value() {
    let ir = super::super::bug_classes::ir();
    let direct: Vec<&str> = attach_lines()
        .filter(|l| l.ends_with(".by_value, blocking: true"))
        // bound by the managed prelude (managed.rs), not by the attach emitter
        .filter(|l| !l.contains(":AzRefAny_newHostHandle,"))
        .collect();
    let aggregates = ir
        .functions
        .iter()
        .filter(|f| f.return_type.as_deref().is_some_and(|r| ir.is_value_aggregate(r)))
        .count();
    assert!(aggregates > 1000, "only {aggregates} aggregate returns in the IR");
    let twins = attach_lines().filter(|l| l.contains("Byref, [:pointer")).count();
    assert!(twins > 1000, "only {twins} twins bound");
    let shown: Vec<&&str> = direct.iter().take(20).collect();
    assert!(
        direct.is_empty(),
        "{} aggregate return(s) still bound by value (first {}):\n  {}",
        direct.len(),
        shown.len(),
        shown.iter().map(|l| **l).collect::<Vec<_>>().join("\n  ")
    );
}

#[test]
fn an_owned_aggregate_argument_of_a_twinned_function_is_passed_by_pointer() {
    let ir = super::super::bug_classes::ir();
    let f = ir
        .functions
        .iter()
        .find(|f| {
            f.return_type.as_deref().is_some_and(|r| ir.is_value_aggregate(r))
                && f.args.iter().any(|a| {
                    matches!(a.ref_kind, super::super::ir::ArgRefKind::Owned)
                        && ir.is_value_aggregate(&a.type_name)
                })
        })
        .expect("an aggregate function with an owned aggregate argument exists");
    let symbol = super::super::managed_host_invoker::managed_c_symbol(f);
    let name = functions::ruby_attach_name(&symbol);
    let line = attach_lines()
        .find(|l| l.starts_with(&format!("attach_function :{name}_byref, ")))
        .unwrap_or_else(|| panic!("{name} has no twin attach"));
    assert!(!line.contains(".by_value"), "every aggregate is a pointer:\n{line}");
}
