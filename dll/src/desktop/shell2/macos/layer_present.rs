//! Core Animation layer-backed presentation for promoted CPU frames (`AZ_CPU_PRESENT=layer`).
//!
//! When enabled, a promoted `PresentLayer` surface is hosted in two unflipped sublayers under the
//! view's layer (`clip` with `masksToBounds`, containing `picture` holding an sRGB `CGImage` over
//! an owned copy of the surface freed in [`release_layer_pixels`]), while `drawRect:` continues
//! drawing the rest of the window.
//!
//! Pans and zooms update only the `picture` layer frame (`layer_geometry` converts top-left
//! device pixels to bottom-left point coordinates without layer transforms). Pure geometry and
//! transaction logic are tested in `audit_tests/a10/layer.rs`.

use objc2::{msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize};

/// A rect in points, origin at the bottom left of what it is in, y up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PtRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The layer a frame reports, as the shell needs it (`PresentLayer` of the renderer, without
/// its types): device px of the frame, origin top left, y down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LayerInput {
    /// Which picture the surface holds.
    pub surface_id: u64,
    /// The stamp of the surface's pixels.
    pub generation: u64,
    /// The surface's size, px.
    pub surface_size: (u32, u32),
    /// The surface's pixel `(x, y)` lands at `(scale.0 * x + offset.0, scale.1 * y + offset.1)`.
    pub scale: (f64, f64),
    pub offset: (f64, f64),
    /// What the layer shows in, `(x0, y0, x1, y1)`, half-open.
    pub clip: (i32, i32, i32, i32),
}

/// Where the two layers go.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LayerGeometry {
    /// The clip layer's frame, in the view.
    pub clip: PtRect,
    /// The picture layer's frame, in the clip layer.
    pub picture: PtRect,
}

/// Computes the `clip` frame (in the view) and `picture` frame (in `clip`) in bottom-left point
/// coordinates from a top-left device-pixel `layer`, frame height `frame_h`, and backing `scale`.
///
/// - `clip`: `(x0 / s, (H - y1) / s, (x1 - x0) / s, (y1 - y0) / s)`
/// - `picture`: `((tx - x0) / s, (y1 - (ty + sh * ky)) / s, (sw * kx) / s, (sh * ky) / s)`
pub(crate) fn layer_geometry(layer: &LayerInput, frame_h: u32, scale: f64) -> LayerGeometry {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let (x0, y0, x1, y1) = (
        f64::from(layer.clip.0),
        f64::from(layer.clip.1),
        f64::from(layer.clip.2),
        f64::from(layer.clip.3),
    );
    let h = f64::from(frame_h);
    let width = f64::from(layer.surface_size.0) * layer.scale.0;
    let height = f64::from(layer.surface_size.1) * layer.scale.1;
    LayerGeometry {
        clip: PtRect {
            x: x0 / s,
            y: (h - y1) / s,
            w: (x1 - x0) / s,
            h: (y1 - y0) / s,
        },
        picture: PtRect {
            x: (layer.offset.0 - x0) / s,
            y: (y1 - (layer.offset.1 + height)) / s,
            w: width / s,
            h: height / s,
        },
    }
}

/// What the view's two layers show now.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct Shown {
    /// The layers exist and are in the view's layer.
    pub attached: bool,
    /// They are not hidden.
    pub visible: bool,
    /// The picture layer has contents, of this surface and stamp.
    pub contents: Option<(u64, u64)>,
    pub clip: Option<PtRect>,
    pub picture: Option<PtRect>,
}

/// One change of a frame's transaction.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum LayerOp {
    /// Make the two layers and put them into the view's layer.
    Attach,
    /// The clip layer's frame.
    SetClip(PtRect),
    /// The picture layer's frame: a pan or a zoom step is this alone.
    SetPicture(PtRect),
    /// New contents for the picture layer: a copy of the whole surface, this many bytes.
    SetContents { bytes: usize },
    /// Unhide the clip layer.
    Show,
    /// Hide the clip layer and let go of the picture's contents (the copy of the surface).
    Hide,
}

/// Computes the minimal Core Animation operations and next [`Shown`] state for one frame.
///
/// Hides attached layers if `layer` is `None`; otherwise attaches layers once, updates changed
/// frames, uploads pixel contents only when `(surface_id, generation)` changes (so pan/zoom emits
/// only `[SetPicture]`), and shows the layers if hidden.
pub(crate) fn layer_transaction(
    shown: &Shown,
    layer: Option<&LayerInput>,
    frame_h: u32,
    scale: f64,
) -> (Vec<LayerOp>, Shown) {
    let mut ops = Vec::new();
    let mut next = *shown;
    let Some(layer) = layer else {
        if shown.visible {
            ops.push(LayerOp::Hide);
            next.visible = false;
            next.contents = None;
        }
        return (ops, next);
    };
    if !shown.attached {
        ops.push(LayerOp::Attach);
        next.attached = true;
        // New layers: no frame, no contents, hidden until shown.
        next.visible = false;
        next.contents = None;
        next.clip = None;
        next.picture = None;
    }
    let geometry = layer_geometry(layer, frame_h, scale);
    if next.clip != Some(geometry.clip) {
        ops.push(LayerOp::SetClip(geometry.clip));
        next.clip = Some(geometry.clip);
    }
    if next.picture != Some(geometry.picture) {
        ops.push(LayerOp::SetPicture(geometry.picture));
        next.picture = Some(geometry.picture);
    }
    let contents = (layer.surface_id, layer.generation);
    if next.contents != Some(contents) {
        let (w, h) = layer.surface_size;
        ops.push(LayerOp::SetContents {
            bytes: w as usize * h as usize * 4,
        });
        next.contents = Some(contents);
    }
    if !next.visible {
        ops.push(LayerOp::Show);
        next.visible = true;
    }
    (ops, next)
}

/// How many bytes a transaction hands to AppKit (the copies of the surface it makes).
pub(crate) fn contents_bytes(ops: &[LayerOp]) -> usize {
    ops.iter()
        .map(|op| match op {
            LayerOp::SetContents { bytes } => *bytes,
            _ => 0,
        })
        .sum()
}

/// Returns `true` when `frame` dimensions match the view's backing framebuffer `view` (or `view`
/// is `(0, 0)` before the first `drawRect:`), avoiding misaligned overlays during resize/scale transitions.
pub(crate) fn layer_present_fits(frame: (usize, usize), view: (usize, usize)) -> bool {
    frame.0 > 0 && frame.1 > 0 && (view == (0, 0) || view == frame)
}

/// The two layers of a view and what they show. Lives in the view's ivars; main thread.
#[derive(Default)]
pub(crate) struct LayerHost {
    pub(crate) shown: Shown,
    clip: Option<Retained<AnyObject>>,
    picture: Option<Retained<AnyObject>>,
    /// The layers could not be made or attached: the layer present is off for this view.
    pub(crate) failed: bool,
}

fn ns_rect(r: PtRect) -> NSRect {
    NSRect::new(NSPoint::new(r.x, r.y), NSSize::new(r.w, r.h))
}

/// Core Graphics data-provider release callback freeing the leaked `Box<Vec<u8>>` pixel buffer
/// passed from [`surface_image`].
extern "C" fn release_layer_pixels(
    info: *mut std::ffi::c_void,
    _data: *const std::ffi::c_void,
    _size: usize,
) {
    if !info.is_null() {
        // SAFETY: `info` came from `Box::into_raw` in `surface_image`, and this callback is
        // the only place that takes it back.
        drop(unsafe { Box::from_raw(info.cast::<Vec<u8>>()) });
        #[cfg(test)]
        tests::PIXELS_FREED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Creates an owned sRGB premultiplied RGBA8 `CGImage` (`+1` retain) backed by `pixels`, returning
/// null on size mismatch or CG allocation failure (releasing `pixels` in both cases).
///
/// # Safety
/// Calls Core Graphics APIs; safe from any thread.
unsafe fn surface_image(pixels: Vec<u8>, width: usize, height: usize) -> *mut std::ffi::c_void {
    use std::ffi::c_void;

    use super::cg_present;

    let stride = width * 4;
    if width == 0 || height == 0 || pixels.len() != stride * height {
        return std::ptr::null_mut();
    }
    let space = cg_present::CGColorSpaceCreateWithName(cg_present::kCGColorSpaceSRGB);
    if space.is_null() {
        return std::ptr::null_mut();
    }
    let len = pixels.len();
    let owned = Box::into_raw(Box::new(pixels));
    // The Vec's buffer does not move when the Vec itself is boxed and leaked.
    let data = (*owned).as_ptr();
    let provider = cg_present::CGDataProviderCreateWithData(
        owned.cast::<c_void>(),
        data.cast::<c_void>(),
        len,
        Some(release_layer_pixels),
    );
    if provider.is_null() {
        drop(Box::from_raw(owned));
        cg_present::CGColorSpaceRelease(space);
        return std::ptr::null_mut();
    }
    let image = cg_present::CGImageCreate(
        width,
        height,
        8,
        32,
        stride,
        space,
        cg_present::RGBA8_PREMULTIPLIED,
        provider,
        std::ptr::null(),
        true,
        cg_present::INTENT_DEFAULT,
    );
    // Image retains provider and color space; releasing here lets the provider free `pixels` on failure.
    cg_present::CGDataProviderRelease(provider);
    cg_present::CGColorSpaceRelease(space);
    image
}

impl LayerHost {
    /// Creates the `clip` and `picture` sublayers under `view`'s layer (below subviews, above
    /// `drawRect:`), returning `false` if layer creation fails.
    ///
    /// # Safety
    /// Must be called on the main thread.
    unsafe fn attach(&mut self, view: &NSView) -> bool {
        let host = match view.layer() {
            Some(layer) => layer,
            None => {
                view.setWantsLayer(true);
                match view.layer() {
                    Some(layer) => layer,
                    None => return false,
                }
            }
        };
        let clip: Option<Retained<AnyObject>> = msg_send![objc2::class!(CALayer), new];
        let picture: Option<Retained<AnyObject>> = msg_send![objc2::class!(CALayer), new];
        let (Some(clip), Some(picture)) = (clip, picture) else {
            return false;
        };
        let _: () = msg_send![&*clip, setMasksToBounds: true];
        let _: () = msg_send![&*clip, setHidden: true];
        let _: () = msg_send![&*clip, addSublayer: &*picture];
        let _: () = msg_send![&*host, insertSublayer: &*clip, atIndex: 0u32];
        self.clip = Some(clip);
        self.picture = Some(picture);
        true
    }

    /// Take the layers out of the view's layer and forget them.
    ///
    /// # Safety
    /// Main thread.
    pub(crate) unsafe fn detach(&mut self) {
        if let Some(clip) = self.clip.take() {
            let _: () = msg_send![&*clip, removeFromSuperlayer];
        }
        self.picture = None;
        self.shown = Shown::default();
    }

    /// The picture layer's contents: an image over `pixels` (see the module: who owns them).
    ///
    /// # Safety
    /// Main thread.
    unsafe fn set_contents(&self, pixels: Vec<u8>, width: usize, height: usize) -> bool {
        let Some(picture) = self.picture.as_ref() else {
            return false;
        };
        let _span = azul_layout::probe::Probe::span("layer_present_contents");
        let image = surface_image(pixels, width, height);
        if image.is_null() {
            return false;
        }
        let _: () = msg_send![&**picture, setContents: image.cast_const().cast::<AnyObject>()];
        // The layer holds the image now.
        super::cg_present::CGImageRelease(image);
        true
    }

    /// One layer's frame.
    ///
    /// # Safety
    /// Main thread.
    unsafe fn set_frame(layer: Option<&Retained<AnyObject>>, frame: PtRect) {
        if let Some(layer) = layer {
            let _: () = msg_send![&**layer, setFrame: ns_rect(frame)];
        }
    }

    /// Hide or unhide the clip layer; hiding lets go of the picture's contents.
    ///
    /// # Safety
    /// Main thread.
    unsafe fn set_hidden(&self, hidden: bool) {
        if let Some(clip) = self.clip.as_ref() {
            let _: () = msg_send![&**clip, setHidden: hidden];
        }
        if hidden {
            if let Some(picture) = self.picture.as_ref() {
                let _: () = msg_send![&**picture, setContents: std::ptr::null::<AnyObject>()];
            }
        }
    }

    /// Applies `ops` in a single `CATransaction` with implicit animations disabled, updating
    /// `self.shown` on success or detaching layers and setting `self.failed` on failure.
    ///
    /// # Safety
    /// Must be called on the main thread.
    pub(crate) unsafe fn apply(
        &mut self,
        view: &NSView,
        ops: &[LayerOp],
        next: Shown,
        surface: impl FnOnce() -> Option<(Vec<u8>, usize, usize)>,
    ) -> bool {
        if ops.is_empty() {
            return true;
        }
        let _span = azul_layout::probe::Probe::span("layer_present_transaction");
        let mut surface = Some(surface);
        let mut ok = true;
        let _: () = msg_send![objc2::class!(CATransaction), begin];
        let _: () = msg_send![objc2::class!(CATransaction), setDisableActions: true];
        for op in ops {
            match *op {
                LayerOp::Attach => ok = self.attach(view),
                LayerOp::SetClip(frame) => Self::set_frame(self.clip.as_ref(), frame),
                LayerOp::SetPicture(frame) => Self::set_frame(self.picture.as_ref(), frame),
                LayerOp::SetContents { .. } => {
                    ok = match surface.take().and_then(|read| read()) {
                        Some((pixels, width, height)) => self.set_contents(pixels, width, height),
                        None => false,
                    };
                }
                LayerOp::Show => self.set_hidden(false),
                LayerOp::Hide => self.set_hidden(true),
            }
            if !ok {
                break;
            }
        }
        if ok {
            self.shown = next;
        } else {
            self.detach();
            self.failed = true;
        }
        let _: () = msg_send![objc2::class!(CATransaction), commit];
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many copies of a surface their image's provider has freed.
    pub(super) static PIXELS_FREED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// The layer of the user's window (2940 x 1912 px at a scale of 2): a 3964 x 2936 surface
    /// (the view and 256 pt of overscan on each side) under the clip (100, 76) .. (2940, 1876).
    fn layer(scale: f64, offset: (f64, f64), generation: u64) -> LayerInput {
        LayerInput {
            surface_id: 7,
            generation,
            surface_size: (3964, 2936),
            scale: (scale, scale),
            offset,
            clip: (100, 76, 2940, 1876),
        }
    }

    fn pt(x: f64, y: f64, w: f64, h: f64) -> PtRect {
        PtRect { x, y, w, h }
    }

    /// Verifies top-left device rects convert to bottom-left point geometry identically across
    /// Retina (2x) and 1x backing scales.
    #[test]
    fn the_layers_are_placed_flipped_and_in_points() {
        let zoomed = layer_geometry(&layer(1.5, (-300.0, -200.0), 1), 1912, 2.0);
        assert_eq!(zoomed.clip, pt(50.0, 18.0, 1420.0, 900.0));
        assert_eq!(zoomed.picture, pt(-200.0, -1164.0, 2973.0, 2202.0));
        let at_one = LayerInput {
            surface_id: 7,
            generation: 1,
            surface_size: (1982, 1468),
            scale: (1.5, 1.5),
            offset: (-150.0, -100.0),
            clip: (50, 38, 1470, 938),
        };
        assert_eq!(layer_geometry(&at_one, 956, 1.0), zoomed, "the same points at a scale of 1");
        let rest = layer_geometry(&layer(1.0, (-412.0, -436.0), 1), 1912, 2.0);
        assert_eq!(rest.picture, pt(-256.0, -312.0, 1982.0, 1468.0));
        // The picture's top edge, from the clip's top, in y-down terms: (ty - y0) / s.
        assert_eq!(rest.clip.h - (rest.picture.y + rest.picture.h), (-436.0 - 76.0) / 2.0);
    }

    /// Verifies pan and zoom emit only `SetPicture` (zero surface pixel copies), while new surface
    /// generations emit `SetContents` and clip changes emit `SetClip`.
    #[test]
    fn a_pan_or_a_zoom_step_is_one_layer_property_and_no_byte() {
        let rest = layer(1.0, (-412.0, -436.0), 3);
        let (first, shown) = layer_transaction(&Shown::default(), Some(&rest), 1912, 2.0);
        assert_eq!(
            first,
            vec![
                LayerOp::Attach,
                LayerOp::SetClip(pt(50.0, 18.0, 1420.0, 900.0)),
                LayerOp::SetPicture(pt(-256.0, -312.0, 1982.0, 1468.0)),
                LayerOp::SetContents { bytes: 46_553_216 },
                LayerOp::Show,
            ]
        );
        assert_eq!(contents_bytes(&first), 3964 * 2936 * 4);
        assert!(shown.attached && shown.visible && shown.contents == Some((7, 3)));

        // Unchanged frame emits no ops.
        let (again, same) = layer_transaction(&shown, Some(&rest), 1912, 2.0);
        assert!(again.is_empty() && same == shown);

        // A pan by 12 pt to the left: 24 px.
        let (pan, shown) = layer_transaction(&shown, Some(&layer(1.0, (-436.0, -436.0), 3)), 1912, 2.0);
        assert_eq!(pan, vec![LayerOp::SetPicture(pt(-268.0, -312.0, 1982.0, 1468.0))]);
        assert_eq!(contents_bytes(&pan), 0);

        // A zoom step.
        let (zoom, shown) = layer_transaction(&shown, Some(&layer(1.5, (-300.0, -200.0), 3)), 1912, 2.0);
        assert_eq!(zoom, vec![LayerOp::SetPicture(pt(-200.0, -1164.0, 2973.0, 2202.0))]);
        assert_eq!(contents_bytes(&zoom), 0);

        // The renderer painted a strip of the surface (another stamp), the layer stays put.
        let (strip, shown) = layer_transaction(&shown, Some(&layer(1.5, (-300.0, -200.0), 4)), 1912, 2.0);
        assert_eq!(strip, vec![LayerOp::SetContents { bytes: 46_553_216 }]);
        assert_eq!(shown.contents, Some((7, 4)));

        // The view's box changed (a panel opened beside the map): both frames, no contents.
        let narrower = LayerInput { clip: (100, 76, 2540, 1876), ..layer(1.5, (-300.0, -200.0), 4) };
        let (resized, _) = layer_transaction(&shown, Some(&narrower), 1912, 2.0);
        assert_eq!(resized, vec![LayerOp::SetClip(pt(50.0, 18.0, 1220.0, 900.0))]);
    }

    /// Verifies omitting the promoted layer hides active layers and clears cached contents, and
    /// re-promoting uploads pixels again.
    #[test]
    fn a_frame_without_a_layer_hides_the_layers_and_lets_go_of_the_pixels() {
        let rest = layer(1.0, (-412.0, -436.0), 3);
        let (_, shown) = layer_transaction(&Shown::default(), Some(&rest), 1912, 2.0);
        let (hide, hidden) = layer_transaction(&shown, None, 1912, 2.0);
        assert_eq!(hide, vec![LayerOp::Hide]);
        assert!(hidden.attached && !hidden.visible && hidden.contents.is_none());
        let (nothing, still) = layer_transaction(&hidden, None, 1912, 2.0);
        assert!(nothing.is_empty() && still == hidden);
        // Hidden/unattached layers emit no ops when omitted.
        assert!(layer_transaction(&Shown::default(), None, 0, 0.0).0.is_empty());
        // The same layer again: its frames are still right, its pixels are handed over.
        let (back, _) = layer_transaction(&hidden, Some(&rest), 1912, 2.0);
        assert_eq!(back, vec![LayerOp::SetContents { bytes: 46_553_216 }, LayerOp::Show]);
    }

    /// A10-06: a layer is used only over a frame of the view's own size. A frame of another
    /// size is shown rescaled (a resize or a change of scale in flight), and the layer,
    /// placed by the frame's pixels, would not lie on it.
    #[test]
    fn a_layer_is_only_used_over_a_frame_of_the_views_size() {
        assert!(layer_present_fits((2940, 1912), (2940, 1912)));
        assert!(layer_present_fits((2940, 1912), (0, 0)), "before the view's first drawRect:");
        assert!(!layer_present_fits((2940, 1912), (1470, 956)), "the view is still at a scale of 1");
        assert!(!layer_present_fits((2940, 1912), (2940, 1910)));
        assert!(!layer_present_fits((0, 0), (0, 0)));
    }

    /// Verifies `CGImage` pixel copies stay alive until `CGImageRelease` and invalid sizes free immediately.
    #[test]
    fn the_pixels_of_a_layer_image_are_freed_with_the_image() {
        use std::sync::atomic::Ordering;
        let before = PIXELS_FREED.load(Ordering::SeqCst);
        // 4 x 3 px of opaque red.
        let pixels: Vec<u8> = [255u8, 0, 0, 255].repeat(12);
        let image = unsafe { surface_image(pixels, 4, 3) };
        assert!(!image.is_null(), "Core Graphics makes an image over 4 x 3 px of RGBA8");
        assert_eq!(PIXELS_FREED.load(Ordering::SeqCst), before, "the image holds its pixels");
        unsafe { super::super::cg_present::CGImageRelease(image) };
        assert_eq!(PIXELS_FREED.load(Ordering::SeqCst), before + 1, "freed with the image");
        // The wrong size: no image, and the buffer is dropped by the function itself.
        assert!(unsafe { surface_image(vec![0; 10], 4, 3) }.is_null());
    }
}
