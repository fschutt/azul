//! The pictures of the surfaces of transient windows: what a window keeps of them, and how a picture
//! of the window paints them over the page.
//!
//! On a desktop a sheet is a window of its own, and the frame of the page does not hold it. The headless
//! backend gives the window the last frame of each surface. These tests hold the half of the engine:
//! the manager keeps them, a closed window's picture is not shown, and the painting puts each at the place
//! the window stands, the last opened on top.

use std::sync::Arc;

use azul_core::{
    dom::DomId,
    geom::{LogicalPosition, LogicalRect, LogicalSize, OptionLogicalSize},
    id::NodeId,
    transient::{TransientAnchor, TransientDismiss, TransientDock, TransientTearoff},
};

use super::{SurfacePicture, MAX_SURFACE_PICTURES, MAX_SURFACE_SIDE};
use crate::transient::{TransientPlacement, TransientWindowManager};

/// A picture of one colour, `w` x `h` device pixels, its top left at `(x, y)` logical pixels.
fn solid(owner: DomId, x: f32, y: f32, w: u32, h: u32, rgba: [u8; 4]) -> SurfacePicture {
    SurfacePicture::new(
        owner,
        LogicalPosition::new(x, y),
        w,
        h,
        Arc::new(rgba.repeat((w * h) as usize)),
    )
    .expect("a well-formed picture")
}

fn placement(node: usize) -> TransientPlacement {
    TransientPlacement {
        node: NodeId::new(node),
        anchor_rect: LogicalRect::new(LogicalPosition::new(0.0, 0.0), LogicalSize::new(10.0, 10.0)),
        anchor: TransientAnchor::Bottom,
        dismiss: TransientDismiss::Outside,
        size: OptionLogicalSize::None,
        tearoff: TransientTearoff::None,
        torn: false,
        material: azul_core::window::WindowBackgroundMaterial::Opaque,
        dock: TransientDock::Popup,
    }
}

fn sized(_: DomId, _: &TransientPlacement) -> Option<LogicalSize> {
    Some(LogicalSize::new(100.0, 50.0))
}

#[test]
fn a_picture_with_no_pixels_or_the_wrong_number_of_bytes_is_refused() {
    let owner = DomId { inner: 1 };
    let at = LogicalPosition::zero();
    assert!(SurfacePicture::new(owner, at, 0, 4, Arc::new(Vec::new())).is_none(), "no width");
    assert!(SurfacePicture::new(owner, at, 4, 0, Arc::new(Vec::new())).is_none(), "no height");
    assert!(
        SurfacePicture::new(owner, at, 2, 2, Arc::new(vec![0; 15])).is_none(),
        "one byte short of 2 x 2 pixels"
    );
    assert!(
        SurfacePicture::new(owner, at, 2, 2, Arc::new(vec![0; 17])).is_none(),
        "one byte too many"
    );
    assert!(SurfacePicture::new(owner, at, 2, 2, Arc::new(vec![0; 16])).is_some());
}

#[test]
fn a_picture_wider_than_any_screen_is_refused_and_does_not_allocate_its_size() {
    let owner = DomId { inner: 1 };
    let at = LogicalPosition::zero();
    let side = MAX_SURFACE_SIDE + 1;
    // The bytes of a picture that wide and one pixel high are there. A side over the cap is refused
    // all the same: a surface is as big as a screen.
    let bytes = Arc::new(vec![0_u8; side as usize * 4]);
    assert!(SurfacePicture::new(owner, at, side, 1, Arc::clone(&bytes)).is_none());
    assert!(SurfacePicture::new(owner, at, 1, side, bytes).is_none());
    // A size that overflows the count of bytes is refused, not computed.
    assert!(SurfacePicture::new(owner, at, u32::MAX, u32::MAX, Arc::new(Vec::new())).is_none());
}

#[test]
fn a_picture_handed_up_shares_its_pixels_and_stands_where_its_window_stands() {
    let nested = solid(DomId { inner: 7 }, 10.0, 20.0, 4, 4, [1, 2, 3, 255]);
    let up = nested.handed_up(DomId { inner: 3 }, LogicalPosition::new(100.0, 50.0));
    assert_eq!(up.owner, DomId { inner: 3 }, "it belongs to the window it hangs from, one level up");
    assert_eq!((up.origin.x, up.origin.y), (110.0, 70.0));
    assert!(Arc::ptr_eq(&nested.rgba, &up.rgba), "the pixels are not copied");
    assert_eq!((up.width, up.height), (4, 4));
}

#[test]
fn the_picture_of_a_window_that_closed_is_not_shown() {
    let mut m = TransientWindowManager::new();
    m.reconcile(&[placement(4), placement(5)], sized);
    let doms: Vec<DomId> = m.open_windows().iter().map(|w| w.content_dom).collect();
    assert_eq!(doms.len(), 2, "premise: two windows are open");
    m.set_surface_pictures(vec![
        solid(doms[0], 0.0, 0.0, 2, 2, [255, 0, 0, 255]),
        solid(doms[1], 0.0, 0.0, 2, 2, [0, 0, 255, 255]),
    ]);
    let shown = |m: &TransientWindowManager| m.shown_surface_pictures().map(|p| p.owner).collect::<Vec<_>>();
    assert_eq!(shown(&m), doms, "both are shown, in the order the windows opened");

    m.dismiss(NodeId::new(4)).expect("premise: it is open");
    assert_eq!(shown(&m), vec![doms[1]], "the one that closed is gone at once, before the shell says anything");

    // A picture that belongs to no window of this manager is never shown.
    m.set_surface_pictures(vec![solid(DomId { inner: 99 }, 0.0, 0.0, 2, 2, [0, 255, 0, 255])]);
    assert!(shown(&m).is_empty());
    assert_eq!(m.surface_pictures().len(), 1, "the manager keeps what the shell gave");
}

#[test]
fn a_window_keeps_the_pictures_of_the_first_surfaces_up_to_its_cap() {
    let mut m = TransientWindowManager::new();
    let many = (0..MAX_SURFACE_PICTURES + 5)
        .map(|i| solid(DomId { inner: i }, 0.0, 0.0, 1, 1, [0, 0, 0, 255]))
        .collect();
    m.set_surface_pictures(many);
    assert_eq!(m.surface_pictures().len(), MAX_SURFACE_PICTURES);
    assert_eq!(m.surface_pictures()[0].owner, DomId { inner: 0 }, "the first ones stay");
    // The next offer within the cap is kept whole.
    m.set_surface_pictures(vec![solid(DomId { inner: 1 }, 0.0, 0.0, 1, 1, [0, 0, 0, 255])]);
    assert_eq!(m.surface_pictures().len(), 1);
}

#[cfg(feature = "cpurender")]
mod painted {
    use super::*;
    use crate::{cpurender::AzulPixmap, transient_surface::paint_surface_pictures};

    fn page(w: u32, h: u32) -> AzulPixmap {
        let mut page = AzulPixmap::new(w, h).expect("a pixmap");
        page.fill(255, 255, 255, 255);
        page
    }

    fn pixel(page: &AzulPixmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * page.width() + x) * 4) as usize;
        let d = page.data();
        [d[i], d[i + 1], d[i + 2], d[i + 3]]
    }

    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn a_surface_is_painted_over_the_page_where_it_stands_and_nowhere_else() {
        let mut page = page(40, 30);
        let red = solid(DomId { inner: 1 }, 5.0, 4.0, 10, 8, RED);
        paint_surface_pictures(&mut page, 1.0, [&red]);
        assert_eq!(pixel(&page, 5, 4), RED, "its top left");
        assert_eq!(pixel(&page, 14, 11), RED, "its bottom right");
        assert_eq!(pixel(&page, 4, 4), WHITE, "the column before it");
        assert_eq!(pixel(&page, 15, 11), WHITE, "the column after it");
        assert_eq!(pixel(&page, 5, 3), WHITE, "the row above it");
        assert_eq!(pixel(&page, 5, 12), WHITE, "the row below it");
    }

    #[test]
    fn the_surface_opened_last_is_on_top() {
        let mut page = page(40, 30);
        let first = solid(DomId { inner: 1 }, 5.0, 5.0, 10, 10, RED);
        let last = solid(DomId { inner: 2 }, 10.0, 5.0, 10, 10, BLUE);
        paint_surface_pictures(&mut page, 1.0, [&first, &last]);
        assert_eq!(pixel(&page, 7, 7), RED, "only the first is here");
        assert_eq!(pixel(&page, 12, 7), BLUE, "both are here: the last is on top");
        assert_eq!(pixel(&page, 17, 7), BLUE, "only the last is here");
    }

    #[test]
    fn a_window_on_a_display_of_two_pixels_per_point_puts_the_surface_at_twice_its_origin() {
        let mut page = page(80, 60);
        // 20 x 20 device pixels, the size of 10 x 10 points.
        let red = solid(DomId { inner: 1 }, 5.0, 4.0, 20, 20, RED);
        paint_surface_pictures(&mut page, 2.0, [&red]);
        assert_eq!(pixel(&page, 10, 8), RED, "the origin is in points: (5, 4) is (10, 8) pixels");
        assert_eq!(pixel(&page, 29, 27), RED);
        assert_eq!(pixel(&page, 9, 8), WHITE);
        assert_eq!(pixel(&page, 30, 27), WHITE);
    }

    #[test]
    fn a_surface_that_reaches_past_the_page_is_cut_at_its_edge() {
        let mut page = page(40, 30);
        let past_the_corner = solid(DomId { inner: 1 }, 35.0, 25.0, 10, 10, RED);
        let before_the_corner = solid(DomId { inner: 2 }, -5.0, -5.0, 10, 10, BLUE);
        let far_away = solid(DomId { inner: 3 }, 4000.0, -4000.0, 10, 10, RED);
        paint_surface_pictures(&mut page, 1.0, [&past_the_corner, &before_the_corner, &far_away]);
        assert_eq!(pixel(&page, 39, 29), RED, "the part inside the page is there");
        assert_eq!(pixel(&page, 0, 0), BLUE);
        assert_eq!(pixel(&page, 4, 4), BLUE);
        assert_eq!(pixel(&page, 5, 5), WHITE);
        assert_eq!(pixel(&page, 20, 15), WHITE, "the one far away touches nothing");
    }

    #[test]
    fn a_surface_that_is_half_transparent_shows_the_page_through() {
        let mut page = page(10, 10);
        // Premultiplied: red at half alpha.
        let glass = solid(DomId { inner: 1 }, 0.0, 0.0, 10, 10, [128, 0, 0, 128]);
        paint_surface_pictures(&mut page, 1.0, [&glass]);
        let [r, g, b, a] = pixel(&page, 5, 5);
        assert_eq!((r, a), (255, 255), "red over white stays opaque and red");
        assert!((126..=128).contains(&g) && (126..=128).contains(&b), "the white shows through: {g} {b}");
    }

    #[test]
    fn a_surface_with_an_origin_that_is_not_a_number_or_is_infinite_does_not_panic() {
        let mut page = page(10, 10);
        // A NaN is the corner, an infinity is far off the page: the page stays whole.
        let lost = solid(DomId { inner: 1 }, f32::NAN, f32::NAN, 4, 4, RED);
        let far = solid(DomId { inner: 2 }, f32::INFINITY, f32::NEG_INFINITY, 4, 4, BLUE);
        paint_surface_pictures(&mut page, 1.0, [&lost, &far]);
        assert_eq!(pixel(&page, 0, 0), RED, "NaN is the corner");
        assert_eq!(pixel(&page, 3, 3), RED);
        assert_eq!(pixel(&page, 4, 4), WHITE);
        assert_eq!(pixel(&page, 9, 9), WHITE, "the infinite one is nowhere on the page");
    }
}
