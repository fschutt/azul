//! Source-level contract tests verifying that X11 windows load `libEGL` optionally and choose CPU
//! rendering before calling `Egl::new()`.

const X11: &str = include_str!("x11/mod.rs");

#[test]
fn a_machine_without_libegl_still_opens_its_window() {
    assert!(
        !X11.contains("Failed to load libEGL"),
        "a missing libEGL was a reason not to open the window, even for the CPU renderer"
    );
    assert!(
        X11.contains("let egl = if force_cpu {"),
        "the library is loaded when the window may use GL, and its absence is an Option"
    );
}

#[test]
fn a_cpu_window_decides_its_renderer_before_it_loads_libegl() {
    let decided = X11.find("let force_cpu = matches!(").expect("the renderer is decided");
    let loaded = X11.find("Egl::new()").expect("libEGL is loaded somewhere");
    assert!(decided < loaded, "`force_cpu` must be known when libEGL is (not) loaded");
    assert_eq!(X11.matches("let force_cpu = matches!(").count(), 1, "decided once");
}
