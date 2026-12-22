use super::{Patch, Picture, BLACK, FIRST_PATCH, PATCHES, TAKEN};

/// A picture as it is drawn, `#` for black.
fn drawn(rows: &[&str]) -> Picture {
    let (width, height) = (rows[0].len(), rows.len());
    let mut picture = Picture::new(width, height, &vec![255; width * height]);
    for (mark, c) in picture.marks.iter_mut().zip(rows.iter().flat_map(|r| r.bytes())) {
        *mark = u8::from(c == b'#');
    }
    picture
}

fn marked(picture: &Picture, mark: u8) -> String {
    let rows = picture.marks.chunks(picture.width());
    rows.map(|row| row.iter().map(|m| if *m == mark { '#' } else { '.' }).collect::<String>()).collect::<Vec<_>>().join("/")
}

#[test]
fn a_fill_takes_what_hangs_together_and_nothing_else() {
    let mut picture = drawn(&["###.#", "#.#.#", "###.#"]);
    let mut pixels = 0;
    picture.fill((0, 0), TAKEN, |run| pixels += run.right - run.left + 1);
    assert_eq!((marked(&picture, TAKEN).as_str(), pixels), ("###../#.#../###..", 8));
    assert_eq!(marked(&picture, BLACK), "....#/....#/....#");
    // corners do not touch
    let mut picture = drawn(&["#.#", ".#.", "#.#"]);
    picture.fill((1, 1), TAKEN, |_| ());
    assert_eq!(marked(&picture, TAKEN), ".../.#./...");
}

#[test]
fn a_white_pixel_and_a_mark_that_is_there_already_fill_nothing() {
    let mut picture = drawn(&["#.."]);
    for (at, to) in [((1, 0), TAKEN), ((0, 0), BLACK), ((9, 9), TAKEN)] {
        picture.fill(at, to, |_| panic!("nothing to fill"));
    }
    assert_eq!(picture.patch(1, 0), None);
}

#[test]
fn a_patch_keeps_its_number_and_its_size() {
    let mut picture = drawn(&["#.#", "#.#", "#.."]);
    let first = picture.patch(0, 0).expect("black");
    assert_eq!(first, Patch { mark: FIRST_PATCH, pixels: 3 });
    assert_eq!(picture.patch(2, 0).expect("black"), Patch { mark: FIRST_PATCH + 1, pixels: 2 });
    assert_eq!(picture.patch(0, 2), Some(first));
}

#[test]
fn more_patches_than_numbers_take_the_oldest_number_again() {
    let row = "#.".repeat(PATCHES + 20);
    let mut picture = drawn(&[&row]);
    for i in 0..PATCHES + 20 {
        let patch = picture.patch(2 * i, 0).expect("black");
        assert_eq!(patch.pixels, 1);
        assert_eq!(picture.patch(0, 0).map(|p| p.pixels), Some(1), "the first is asked for all the time and stays");
    }
    let marks: Vec<u8> = (0..PATCHES + 20).map(|i| picture.mark(2 * i, 0)).collect();
    assert_eq!(marks.iter().filter(|m| **m == BLACK).count(), 20, "as many lost their number");
}

#[test]
fn an_empty_purse_ends_the_work() {
    let picture = drawn(&["####", "####"]);
    assert!(picture.pay(8 * 63));
    assert!(!picture.pay(8));
    assert!(picture.try_on(|_| Some(())).is_none());
}

#[test]
fn a_shadow_across_the_picture_does_not_matter() {
    let (width, height) = (160, 20);
    // black squares of 8 px on white, and the light falls from full on the left to a third on the right
    let luma: Vec<u8> = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let light = 255 - 170 * x / width;
            let dark = (x / 8 + y / 8) % 2 == 0;
            u8::try_from(if dark { light / 5 } else { light }).expect("a byte")
        })
        .collect();
    let picture = Picture::new(width, height, &luma);
    let right = (0..width * height).filter(|i| {
        let (x, y) = (i % width, i / width);
        picture.is_black(x, y) == ((x / 8 + y / 8) % 2 == 0)
    });
    assert!(right.count() > width * height * 95 / 100);
}
