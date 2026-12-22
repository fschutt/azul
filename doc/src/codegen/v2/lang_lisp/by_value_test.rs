//! What makes the counter example run in SBCL: unions that libffi can pass, and an event loop without floating-point traps.

use super::super::{bug_classes::ir, config::CodegenConfig};

fn generated() -> &'static str {
    static OUT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    OUT.get_or_init(|| super::generate(ir(), &CodegenConfig::c_header()).expect("lisp codegen"))
}

fn position(needle: &str) -> usize {
    generated()
        .find(needle)
        .unwrap_or_else(|| panic!("no `{needle}` in azul.lisp"))
}

#[test]
fn unions_are_described_before_the_first_function_is_declared() {
    assert!(
        position("(defmethod cffi::make-libffi-type-descriptor ((type cffi::foreign-union-type))")
            < position("\n(defcfun ")
    );
}

/// `Option<LogicalPosition>`: the tag and x in an integer register, y alone in a float register. With integer words for all of it the
/// y of a cursor position came back as 0.
#[test]
fn a_small_union_with_floats_says_which_eight_bytes_they_are() {
    let table = &generated()[position("(defparameter *float-eightbytes*")
        ..position("(defmethod cffi::make-libffi-type-descriptor")];
    assert!(
        table.contains("(az-option-logical-position nil t)"),
        "{table}"
    );
    let listed = table
        .lines()
        .filter(|line| line.trim_start().starts_with("(az-"))
        .count();
    assert_eq!(listed, super::float_unions(ir()).len());
    assert!(listed > 1);
    // every name in the list is a union of the binding: a name that is spelled in another way would be ignored without a word
    for name in table
        .lines()
        .filter_map(|line| line.trim_start().strip_prefix('(')?.split(' ').next())
        .filter(|name| name.starts_with("az-"))
    {
        position(&format!("\n(defcunion {name}\n"));
    }
}

#[test]
fn the_event_loop_runs_without_float_traps() {
    let macro_at = position("(defmacro %without-float-traps (form)");
    let run_at = position("\n(defun app-run (obj root-window)");
    assert!(macro_at < run_at);
    let run = &generated()[run_at..];
    let run = &run[..run.find("(export").unwrap()];
    assert!(
        run.contains("(%without-float-traps (azul-internal::%az-app-run "),
        "{run}"
    );
}

#[test]
fn the_parentheses_of_the_module_match() {
    // outside of strings, comments and character literals
    let (mut depth, mut in_string, mut escaped) = (0i64, false, false);
    for (number, line) in generated().lines().enumerate() {
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if in_string {
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' => in_string = false,
                    _ => {}
                }
                continue;
            }
            match c {
                ';' => break,
                '"' => in_string = true,
                '#' if chars.peek() == Some(&'\\') => {
                    chars.next();
                    chars.next();
                }
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            assert!(
                depth >= 0,
                "one parenthesis too many in line {}",
                number + 1
            );
        }
    }
    assert_eq!(depth, 0);
}
