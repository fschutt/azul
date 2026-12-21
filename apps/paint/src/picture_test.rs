use super::*;

const PAPER: ColorU = ColorU { r: 250, g: 250, b: 246, a: 255 };

#[test]
fn a_picture_keeps_its_proportions_on_every_canvas() {
    assert_eq!(place(1000, 500, 200, 100), (0, 0, 1000, 500), "the same shape fills it");
    assert_eq!(place(1000, 500, 100, 100), (250, 0, 500, 500), "a square stands in the middle");
    assert_eq!(place(400, 800, 100, 50), (0, 300, 400, 200), "a wide one lies in the middle");
    assert_eq!(place(10, 10, 0, 5), (0, 0, 0, 0));
    assert_eq!(place(10, 10, 100_000, 1), (0, 4, 10, 1), "never thinner than a pixel");
}

#[test]
fn the_paper_shows_around_the_picture_and_through_its_transparent_parts() {
    // Two pixels, red and fully transparent, on a canvas of 2 x 3.
    let image = RawImage::create_rgba8(2, 1, vec![255, 0, 0, 255, 9, 9, 9, 0], false);
    let ground = Ground::new(PAPER, Some(&image), 2, 3);
    assert_eq!(ground.rgb(0, 1), [255, 0, 0]);
    assert_eq!(ground.rgb(1, 1), [250, 250, 246], "transparent");
    assert_eq!(ground.rgb(0, 0), [250, 250, 246], "above it");
    assert_eq!(ground.rgb(0, 2), [250, 250, 246], "below it");
    assert_eq!(Ground::new(PAPER, None, 2, 3).rgb(1, 1), [250, 250, 246]);
}

#[test]
fn base64_pads_as_the_rfc_says() {
    for (plain, coded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
        assert_eq!(base64(plain.as_bytes()), coded);
    }
}
