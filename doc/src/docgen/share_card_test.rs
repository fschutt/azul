// Tests of the picture a chat shows under a link (share_card.rs).
use super::*;

fn painter() -> Painter {
    Painter::new(Path::new(env!("CARGO_MANIFEST_DIR")), &ToolSettings::default()).unwrap()
}

fn card<'a>(title: &'a str, picture: Option<&'a RgbaImage>) -> Card<'a> {
    Card { brand: "Azlin", title, text: "Mail & more, on <your> servers.", address: "azul.rs/apps/mail", accent: Some("green"), picture }
}

fn pixels(bytes: &[u8]) -> RgbaImage {
    image::load_from_memory(bytes).unwrap().into_rgba8()
}

/// How many pixels of a part of the card are light: the letters.
fn light(image: &RgbaImage, x: std::ops::Range<u32>, y: std::ops::Range<u32>) -> usize {
    y.flat_map(|y| x.clone().map(move |x| (x, y))).filter(|(x, y)| image.get_pixel(*x, *y).0[..3].iter().all(|c| *c > 170)).count()
}

#[test]
fn a_card_has_its_size_its_ground_the_orb_and_the_words() {
    let image = pixels(&painter().draw(&card("Mail", None)).unwrap());
    assert_eq!(image.dimensions(), (WIDTH, HEIGHT));
    let [r, g, b, _] = image.get_pixel(1150, 300).0;
    assert!(g > r && g > b && g < 100, "the ground is the dark green band: {r} {g} {b}");
    assert!(light(&image, 72..700, 206..290) > 300, "the title is drawn");
    assert!(light(&image, 72..700, 300..360) > 100, "the text is drawn");
    assert_eq!(light(&image, 900..1200, 400..540), 0, "nothing stands on the right without a picture");
}

#[test]
fn the_picture_of_the_page_stands_on_the_right_and_its_corner_is_round() {
    let window = RgbaImage::from_pixel(1280, 800, image::Rgba([250, 250, 250, 255]));
    let image = pixels(&painter().draw(&card("Mail", Some(&window))).unwrap());
    assert_eq!(image.dimensions(), (WIDTH, HEIGHT), "a wide picture runs out of the card and does not widen it");
    assert!(image.get_pixel(PICTURE_LEFT + 200, PICTURE_TOP + 200).0[0] > 230);
    assert!(image.get_pixel(PICTURE_LEFT, PICTURE_TOP).0[0] < 120, "the corner shows the ground");
    assert!(image.get_pixel(PICTURE_LEFT - 20, 300).0[0] < 120, "the words end before the picture");
}

#[test]
fn every_accent_of_the_site_and_the_blog_can_be_drawn() {
    let painter = painter();
    for accent in super::super::site_map::ACCENTS {
        painter.draw(&Card { accent: Some(accent), ..card("A title that is a good deal longer than the others", None) }).unwrap_or_else(|e| panic!("{accent}: {e}"));
    }
    painter.draw(&Card { accent: None, ..card("Blog", None) }).unwrap();
    assert!(painter.draw(&Card { accent: Some("mauve"), ..card("x", None) }).is_err());
}
