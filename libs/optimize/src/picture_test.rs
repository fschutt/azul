use super::*;

/// A picture with soft light, some noise and hard edges, as a PNG that nobody made small: so what a form gains does not hang on the one who
/// wrote the PNG.
fn scene(width: usize, height: usize, alpha: bool) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(width * height * 4);
    let mut noise = 7u32;
    for y in 0..height {
        for x in 0..width {
            noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let grain = (noise >> 16) % 9;
            let light = (x * 160 / width + y * 60 / height) as u32 + grain;
            let edge = if (x / 24 + y / 24) % 7 == 0 { 40 } else { 0 };
            let solid = if alpha && x < width / 3 { (x * 3 * 255 / width) as u8 } else { 255 };
            rgba.extend_from_slice(&[(light + edge).min(255) as u8, (light / 2 + 60) as u8, (200 - light / 2) as u8, solid]);
        }
    }
    png_of(&rgba, width, height)
}

fn png_of(rgba: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_compression(png::Compression::NoCompression);
    encoder.write_header().unwrap().write_image_data(rgba).unwrap();
    out
}

const WISH: Wish = Wish { loss: true, threads: 2 };

#[test]
fn a_picture_that_a_page_shows_gets_both_forms_and_they_look_the_same() {
    for alpha in [false, true] {
        let file = scene(400, 300, alpha);
        let picture = read(&file).unwrap();
        assert_eq!((picture.width, picture.height, picture.alpha, picture.exact), (400, 300, alpha, true));
        let forms = forms(file.clone(), WISH).unwrap();
        let Form::Made(avif) = forms.avif else { panic!("{:?}", forms.avif) };
        assert_eq!(&avif[4..12], b"ftypavif");
        assert!(avif.len() < file.len() / 3, "{} of {}", avif.len(), file.len());
        let Form::Made(webp) = forms.webp else { panic!("{:?}", forms.webp) };
        assert!(webp.len() < file.len() * 9 / 10, "{} of {}", webp.len(), file.len());
        let back = read(&webp).unwrap();
        assert_eq!(back.rgba, picture.rgba, "WebP keeps each pixel");
    }
}

#[test]
fn a_picture_that_a_script_may_read_keeps_every_pixel() {
    let file = scene(200, 150, true);
    let forms = forms(file.clone(), Wish { loss: false, ..WISH }).unwrap();
    assert_eq!(forms.avif, Form::NotTried(NotTried::EachPixelCounts));
    let Form::Made(webp) = forms.webp else { panic!("{:?}", forms.webp) };
    assert_eq!(read(&webp).unwrap().rgba, read(&file).unwrap().rgba);
}

#[test]
fn what_is_no_still_picture_of_a_known_kind_is_left_as_it_is() {
    assert_eq!(forms(vec![0; 5000], WISH), Err(Left::Kind));
    assert_eq!(forms(b"\xff\xd8\xff".to_vec(), WISH), Err(Left::TooSmall));
    let whole = scene(200, 150, false);
    let mut cut = whole.clone();
    cut.truncate(whole.len() / 2);
    assert_eq!(forms(cut, WISH), Err(Left::Broken));
    // Bytes that were changed anywhere end in an error or a picture and never in the end of the program.
    for at in (8..whole.len()).step_by(whole.len() / 40) {
        let mut bent = whole.clone();
        bent[at] ^= 0x55;
        if let Ok(picture) = read(&bent) {
            assert_eq!(picture.rgba.len(), picture.width * picture.height * 4);
        }
    }
}

#[test]
fn the_strongest_setting_that_is_good_enough_is_found_in_a_few_steps() {
    for (edge, slope) in [(20.0, 0.1), (60.0, 0.15), (120.0, 0.08), (175.0, 0.3)] {
        let mut asked = 0;
        let found = strongest(12, 180, 85.0, |at| {
            asked += 1;
            Some(85.0 + (edge - at as f64) * slope)
        });
        let found = match found {
            Strongest::At(at) => at as f64,
            Strongest::None => 12.0,
            Strongest::NoAnswer => panic!("there was an answer each time"),
        };
        assert!(asked <= 5 && found <= edge && found >= edge - 20.0, "{edge} {slope}: {found} after {asked}");
    }
    assert_eq!(strongest(12, 180, 85.0, |_| Some(10.0)), Strongest::None);
    assert_eq!(strongest(12, 180, 85.0, |_| Some(100.0)), Strongest::At(180));
    assert_eq!(strongest(12, 180, 85.0, |_| None), Strongest::NoAnswer);
}
