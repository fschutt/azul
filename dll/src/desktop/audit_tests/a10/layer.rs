//! Source-level contract checks for the layer-backed macOS CPU view (`AZ_CPU_PRESENT=layer`).
//!
//! Arithmetic and frame updates are tested on macOS in `shell2/macos/layer_present.rs`
//! and in `azul-layout` (`cpurender/present_layer.rs`, `audit_tests/a10/layer.rs`).

use super::{all, body, near, MACOS_RS};

const LAYER_RS: &str = include_str!("../../shell2/macos/layer_present.rs");

/// Promotes frames to a layer only when `AZ_CPU_PRESENT=layer` is set; otherwise `drawRect:` handles presentation.
#[test]
fn the_layer_present_is_off_unless_its_word_is_given() {
    let default = body(MACOS_RS, "impl Default for CpuPresentOptions");
    assert!(default.contains("layer: false"), "the default is the present from the framebuffer alone");
    let parse = body(MACOS_RS, "pub(crate) fn parse_cpu_present_options");
    assert!(parse.contains("\"layer\" => options.layer = true"));
    let sets = all(MACOS_RS, "promote_for_present = ");
    assert_eq!(sets.len(), 1, "set in one place: before each frame of the CPU arm");
    assert!(
        MACOS_RS[sets[0]..].starts_with("promote_for_present = self.cpu_present.layer"),
        "the renderer is asked only under the switch"
    );
    // Every use of the layers in the shell is under the switch.
    for call in ["cpu_view.present_layer(", "cpu_view.hide_present_layer("] {
        for at in all(MACOS_RS, call) {
            assert!(
                near(MACOS_RS, at, "if self.cpu_present.layer {", 2000),
                "`{call}` runs only with AZ_CPU_PRESENT=layer"
            );
        }
    }
}

/// Keeps all layer property setters private to `LayerHost` and wraps each frame's updates in a single `CATransaction` with implicit animations disabled.
#[test]
fn every_layer_change_is_made_in_one_transaction_without_actions() {
    let apply = body(LAYER_RS, "pub(crate) unsafe fn apply");
    let begin = apply.find("CATransaction), begin]").expect("the transaction is opened");
    let quiet = apply.find("CATransaction), setDisableActions: true]").expect("actions are off");
    let commit = apply.find("CATransaction), commit]").expect("the transaction is committed");
    let first_op = apply.find("for op in ops").expect("the ops");
    assert!(begin < quiet && quiet < first_op && first_op < commit);
    assert_eq!(all(LAYER_RS, "CATransaction), begin]").len(), 1, "no other transaction");
    for setter in ["unsafe fn attach", "unsafe fn set_contents", "unsafe fn set_frame", "unsafe fn set_hidden"] {
        let at = LAYER_RS.find(setter).unwrap_or_else(|| panic!("`{setter}` not found - was it renamed?"));
        let line_start = LAYER_RS[..at].rfind('\n').map_or(0, |i| i + 1);
        assert_eq!(LAYER_RS[line_start..at].trim(), "", "`{setter}` is private to the host");
    }
    // The only caller of `apply` is the view's `present_layer`.
    assert_eq!(all(MACOS_RS, "host.apply(").len(), 1);
}

/// Hands Core Animation an owned sRGB copy of the renderer's surface via a `CGDataProvider`
/// release callback, since the renderer replaces its surface before the transaction commits.
#[test]
fn the_layers_image_owns_a_copy_of_the_surface() {
    let at = MACOS_RS.find("layer_present_failed = !cpu_view.present_layer(").expect("the present");
    assert!(
        near(MACOS_RS, at, "with_present_layer_surface(", 600),
        "the surface is borrowed for the copy only"
    );
    assert!(near(MACOS_RS, at, "surface.data().to_vec()", 600), "a copy, not the renderer's memory");
    let image = body(LAYER_RS, "unsafe fn surface_image");
    assert!(image.contains("Box::into_raw(Box::new(pixels))"), "the provider owns the copy");
    assert!(image.contains("Some(release_layer_pixels)"), "and frees it");
    assert!(image.contains("kCGColorSpaceSRGB"), "tagged sRGB at creation");
    assert!(image.contains("RGBA8_PREMULTIPLIED"));
    let release = body(LAYER_RS, "extern \"C\" fn release_layer_pixels");
    assert!(release.contains("Box::from_raw(info.cast::<Vec<u8>>())"));
    assert!(!LAYER_RS.contains("framebuffer.as_ptr()"), "nothing of the view's framebuffer is handed out here");
}

/// Falls back to direct frame presentation on size/scale mismatch and hides/releases layers when `release_regenerable_memory` runs.
#[test]
fn a_resize_and_a_memory_release_fall_back_to_the_frame_alone() {
    let usable = body(MACOS_RS, "pub(crate) fn layer_present_usable");
    assert!(usable.contains("layer_present_fits((w, h), (ivars.width.get(), ivars.height.get()))"));
    assert!(usable.contains("failed"), "a view whose layers failed never asks again");
    let release = body(MACOS_RS, "pub(crate) fn release_regenerable_memory");
    let hidden = release.find("cpu_view.hide_present_layer();").expect("the layers are hidden");
    let dropped = release.find("self.cpu_backend.release_caches();").expect("the surfaces are released");
    assert!(dropped < hidden);
    assert!(release[hidden..].contains("self.redraw_requested = true;"), "a hidden window owes the frame");
    assert!(release[hidden..].contains("self.request_redraw();"), "a shown one gets it now");
}
