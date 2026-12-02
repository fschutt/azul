//! Source-level contract ensuring `libgtk-3` (GTK IM) is lazily loaded only on first caret use.
//!
//! Loading `libgtk-3` pulls in GDK, Pango, Cairo, and GIO, so X11/Wayland windows must only
//! invoke `gtk_im::load` inside a `OnceLock` initializer on first text-field caret positioning.

const LOADER: &str = include_str!("gtk_im.rs");
const X11: &str = include_str!("x11/mod.rs");
const WAYLAND: &str = include_str!("wayland/mod.rs");

#[test]
fn only_the_loader_dlopens_libgtk() {
    assert_eq!(LOADER.matches("Gtk3Im::new()").count(), 1, "the loader is the one that dlopens it");
    assert_eq!(
        X11.matches("Gtk3Im::new()").count(),
        0,
        "the X11 window loaded libgtk-3 when it was created, on every start"
    );
    assert_eq!(
        WAYLAND.matches("Gtk3Im::new()").count(),
        0,
        "the Wayland window loaded libgtk-3 when it was created, on every start"
    );
}

#[test]
fn each_shell_loads_it_on_first_use_only() {
    for (shell, source) in [("X11", X11), ("Wayland", WAYLAND)] {
        let calls: Vec<usize> = source.match_indices("gtk_im::load(").map(|(at, _)| at).collect();
        assert_eq!(calls.len(), 1, "{shell}: one call of the loader");
        let before = &source[calls[0].saturating_sub(60)..calls[0]];
        assert!(
            before.contains("get_or_init(|| "),
            "{shell}: the call is the initialiser of the once-cell, not a line of the window's creation: {before:?}"
        );
    }
}
