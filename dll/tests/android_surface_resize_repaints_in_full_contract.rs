//! Source-level contract verifying Android surface size changes trigger full CPU repaints.
//!
//! All surface-sizing events (`InitWindow`, `WindowResized`, `ConfigChanged`) must update
//! window dimensions through one helper using `surface_size_differs` (both dimensions,
//! bit-exact) so rotations and resizes set `force_full_repaint = true`.
//!
//! Run: `CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/android_surface_resize_repaints_in_full_contract.rs -o /tmp/t && /tmp/t`

use std::{fs, path::Path};

/// The code of the Android shell: comments dropped, whitespace removed (rustfmt breaks the calls over lines).
fn shell() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../dll/src/desktop/shell2/android/mod.rs");
    let src = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Extracts the slice from `needle` through its matching `}` (pass trailing `{` when `needle` ends at the block brace).
fn block<'a>(code: &'a str, needle: &str) -> &'a str {
    let start = code.find(needle).unwrap_or_else(|| panic!("no `{needle}` in the Android shell"));
    let open = if needle.ends_with('{') {
        start + needle.len() - 1
    } else {
        start + code[start..].find('{').expect("a block follows")
    };
    let mut depth = 0usize;
    for (i, c) in code[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &code[start..open + i + 1];
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced braces after `{needle}`");
}

/// Verifies `apply_surface_size` checks `surface_size_differs` and sets `force_full_repaint` before mutating dimensions.
#[test]
fn a_size_that_changed_asks_for_the_full_repaint() {
    let code = shell();
    let helper = block(&code, "fnapply_surface_size(");
    let question = helper.find("surface_size_differs(window,logical)").unwrap_or_else(|| {
        panic!("the new size is compared with the window's current one before anything is written: {helper}")
    });
    let ask = helper.find("window.cpu_backend.force_full_repaint=true;").expect("a changed size asks for the full repaint");
    let write = helper.find("ws.size.dimensions.width=logical_w;").expect("the helper writes the size");
    assert!(question < ask && ask < write, "the question is asked of the size the window HAS, before the new one is written");
}

/// Verifies `surface_size_differs` compares both width and height bit-exact against current window state.
#[test]
fn the_size_question_is_both_dimensions_of_the_size_the_window_has() {
    let code = shell();
    let question = block(&code, "fnsurface_size_differs(");
    assert!(
        question.contains("now.width.to_bits()!=logical_w.to_bits()||now.height.to_bits()!=logical_h.to_bits()"),
        "the new size is compared with the window's current one, in both dimensions: {question}"
    );
    assert!(
        question.contains("window.common.current_window_state().size.dimensions"),
        "the size compared with is the one the window has (its window state), not one the caller passes: {question}"
    );
}

/// Verifies all surface-sizing events write dimensions exclusively through `apply_surface_size`.
#[test]
fn the_surface_events_write_the_size_through_it() {
    let code = shell();
    assert_eq!(
        code.matches("ws.size.dimensions.width=").count(),
        1,
        "the window's width is written in `apply_surface_size` and nowhere else in the shell"
    );
    assert_eq!(
        code.matches("ws.size.dimensions.height=").count(),
        1,
        "the window's height is written in `apply_surface_size` and nowhere else in the shell"
    );
    for (arm, what) in [
        ("MainEvent::InitWindow{..}=>{", "the surface a rotation or a return from the background made"),
        ("MainEvent::WindowResized{..}=>{", "the resize the system reports"),
        ("MainEvent::ConfigChanged{..}=>{", "the size that came with a new density"),
    ] {
        let body = block(&code, arm);
        assert!(body.contains("apply_surface_size(window,"), "{arm} ({what}) writes the size through `apply_surface_size`");
    }
}
