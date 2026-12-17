use super::super::bug_classes::generated_tree;

/// Every generated unit of the binding, as `codegen all` wrote them.
fn out() -> String {
    generated_tree("ocaml", &["ml", "mli"])
        .into_iter()
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join("\n")
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

/// The first line of `module <module> = struct` whose trimmed text starts
/// with `prefix`, with the more-indented lines that follow it.
fn block_in(module: &str, prefix: &str) -> String {
    let header = format!("module {} = struct", module);
    let text = out();
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.trim_start() == header)
        .unwrap_or_else(|| panic!("no `{}`", header));
    let i = start
        + lines[start..]
            .iter()
            .position(|l| l.trim_start().starts_with(prefix))
            .unwrap_or_else(|| panic!("no line starts with `{}` in `{}`", prefix, module));
    let base = indent(lines[i]);
    let mut text = lines[i].trim().to_string();
    for l in &lines[i + 1..] {
        if l.trim().is_empty() || indent(l) <= base {
            break;
        }
        text.push('\n');
        text.push_str(l.trim());
    }
    text
}

/// The generated lines of the top-level `let <name> ` definition.
fn definition(name: &str) -> String {
    let text = out();
    let lines: Vec<&str> = text.lines().collect();
    let prefix = format!("let {} ", name);
    let i = lines
        .iter()
        .position(|l| l.starts_with(&prefix))
        .unwrap_or_else(|| panic!("no definition `{}`", name));
    let mut text = lines[i].to_string();
    for l in &lines[i + 1..] {
        if !l.starts_with(' ') {
            break;
        }
        text.push('\n');
        text.push_str(l.trim());
    }
    text
}

#[test]
fn an_option_of_a_scalar_is_read_as_its_ocaml_value() {
    let view = definition("az_option_f64_intoSome");
    assert!(
        view.starts_with(
            "let az_option_f64_intoSome (r : az_option_f64 Ctypes.structure) : float option ="
        ),
        "{}",
        view
    );
    assert!(
        view.contains("(Ctypes.ptr Ctypes.double) payload_byte_ptr"),
        "{}",
        view
    );
    let view = definition("az_option_i64_intoSome");
    assert!(view.contains(": int64 option ="), "{}", view);
    assert!(view.contains("(Ctypes.ptr Ctypes.int64_t)"), "{}", view);
    let view = definition("az_option_bool_intoSome");
    assert!(view.contains(": bool option ="), "{}", view);
}

#[test]
fn a_function_returning_an_option_of_a_scalar_returns_an_ocaml_option() {
    assert!(out().contains("val as_float : t -> float option"));
    assert!(out().contains("val as_int : t -> int64 option"));
    assert!(out().contains("val as_bool : t -> bool option"));
    let b = block_in("Json", "let as_float");
    assert!(b.contains("az_option_f64_intoSome"), "{}", b);
}

#[test]
fn an_option_of_a_wrapped_boxed_struct_returns_an_ocaml_option() {
    let view = definition("az_option_gl_context_ptr_intoSome");
    assert!(
        view.starts_with(
            "let az_option_gl_context_ptr_intoSome (r : az_option_gl_context_ptr \
             Ctypes.structure) : az_gl_context_ptr Ctypes.structure option ="
        ),
        "{}",
        view
    );
    assert!(out().contains("val get_gl_context : t -> gl_context_ptr option"));
    for module in ["CallbackInfo", "RenderImageCallbackInfo"] {
        let b = block_in(module, "let get_gl_context");
        assert!(b.contains("az_option_gl_context_ptr_intoSome"), "{}", b);
        assert!(b.contains("make_gl_context_ptr"), "{}", b);
    }
}
