//! The Android and the iOS shell hand the system's insets over through `LayoutWindow::set_safe_area_insets`, pinned in source.
//!
//! The setter is what tells the scroll manager where the on-screen keyboard's top edge is and scrolls the focused field above a
//! keyboard that comes up: a shell that wrote `lw.safe_area_insets` itself would leave the field of a scrolling page under the
//! keyboard (a phone's alarm label, a note, a mail's body), as every typing app did. The shells are compiled for their own
//! targets only, so what they do with an inset is read here.
//!
//!     CARGO_MANIFEST_DIR=$PWD/dll rustc --edition 2021 --test dll/tests/shells_set_the_insets_through_the_layout_windows_setter.rs -o /tmp/t && /tmp/t

use std::{fs, path::Path};

/// The code of a source file: comments dropped, whitespace removed (rustfmt breaks the calls over lines).
fn code(rel: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(rel);
    let src = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    src.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// Whether `code` (whitespace stripped) assigns to `place`: `place=` followed by anything but another `=` (`place==x` is a comparison).
fn assigns(code: &str, place: &str) -> bool {
    let needle = format!("{place}=");
    code.match_indices(&needle).any(|(at, _)| code[at + needle.len()..].chars().next() != Some('='))
}

/// Mutation: a shell writing the field itself (the state of 3d343de6bc): the keyboard's top edge is never told, nothing scrolls.
#[test]
fn no_shell_writes_the_safe_area_insets_of_the_layout_window_itself() {
    for (file, writes) in [
        ("dll/src/desktop/shell2/android/mod.rs", 1),
        ("dll/src/desktop/shell2/ios/mod.rs", 2),
    ] {
        let shell = code(file);
        assert!(!assigns(&shell, "lw.safe_area_insets"), "{file} assigns `lw.safe_area_insets` itself");
        assert!(!assigns(&shell, "lw.safe_area_insets.keyboard"), "{file} assigns the keyboard's inset itself");
        assert_eq!(shell.matches("lw.set_safe_area_insets(").count(), writes, "{file} goes through the setter at each of its {writes} site(s)");
    }
}

/// The comparison the Android shell makes (`lw.safe_area_insets == insets`) is no assignment: the helper tells them apart.
#[test]
fn a_comparison_is_no_assignment() {
    assert!(assigns("lw.safe_area_insets=after;", "lw.safe_area_insets"));
    assert!(!assigns("is_some_and(|lw|lw.safe_area_insets==insets)", "lw.safe_area_insets"));
    assert!(!assigns("if lw.safe_area_insets!=x{}", "lw.safe_area_insets"));
    assert!(assigns("lw.safe_area_insets.keyboard=None;", "lw.safe_area_insets.keyboard"));
}

/// The text of `code` from the first `needle` to the `}` that closes the block that follows it.
fn block<'a>(code: &'a str, needle: &str) -> &'a str {
    let start = code.find(needle).unwrap_or_else(|| panic!("no `{needle}`"));
    let open = start + code[start..].find('{').expect("a block follows");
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

/// The setter is the one writer in the layout crate too, and it is where the keyboard reaches the scroll manager.
#[test]
fn the_setter_tells_the_scroll_manager_and_reveals_the_focused_node() {
    let layout = code("layout/src/window.rs");
    let body = block(&layout, "pubfnset_safe_area_insets(");
    assert!(body.contains("self.safe_area_insets=insets;"), "it stores the insets");
    assert!(body.contains("self.scroll_manager.set_covered_below(self.keyboard_top_edge());"), "it tells the scroll manager where the keyboard's top edge is");
    assert!(body.contains("self.focus_manager.get_focused_node()"), "the focused node is the one revealed");
    assert!(body.contains("self.scroll_node_into_view("), "through the reveal the focus path uses");
    assert!(body.contains("keyboard<=0.0"), "a keyboard that goes away asks for no scroll");
}

/// The keyboard's top edge is read from the window's CURRENT height at every reveal (a rotation changes the height without a word to the
/// insets): the node reveal, its two dry runs and the caret reveal each take it from `keyboard_top_edge`, and the edge is the height less
/// the keyboard.
///
/// Mutation: a reveal that trusts the edge the last insets call stored (stale after a rotation).
#[test]
fn every_reveal_reads_the_keyboards_edge_from_the_current_window_height() {
    let layout = code("layout/src/window.rs");
    let edge = block(&layout, "pubfnkeyboard_top_edge(&self)");
    assert!(edge.contains("self.current_window_state.size.dimensions.height-keyboard"), "the window's height now, less the keyboard");
    assert!(block(&layout, "pubfnscroll_node_into_view(").contains("self.scroll_manager.set_covered_below(self.keyboard_top_edge());"), "the node reveal");
    assert_eq!(
        layout.matches("scroll_manager.set_covered_below(self.keyboard_top_edge());").count(),
        4,
        "the setter, the node reveal and the two dry runs refresh the stored edge"
    );
    assert!(block(&layout, "pubfnscroll_selection_into_view(").contains("self.keyboard_top_edge(),"), "the caret reveal reads it itself");
}
