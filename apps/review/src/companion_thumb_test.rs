//! The small picture for the phone: its size and shape, that the lines and the ink are where they are on the page, and when one is sent.

use super::*;
use crate::model::{InkPoint, Semantic};

fn stroke(semantic: Semantic, points: &[(f32, f32)]) -> Stroke {
    let point = |(x, y): &(f32, f32)| InkPoint { x: *x, y: *y, pressure: 0.5, tilt_x: 0.0, tilt_y: 0.0, t_ms: 0 };
    Stroke { page: 0, semantic, points: points.iter().map(point).collect(), id: 1, epoch: 0, started_unix_ms: 0 }
}

const SIZE: (f32, f32) = (1000.0, 754.0);

/// The colour at (`x`, `y`) of the page.
fn at(t: &Thumbnail, x: f32, y: f32) -> [u8; 3] {
    let (w, h) = (f32::from(t.width), f32::from(t.height));
    let (px, py) = ((x / SIZE.0 * w) as usize, (y / SIZE.1 * h) as usize);
    let i = (py * usize::from(t.width) + px) * 4;
    [t.bytes[i], t.bytes[i + 1], t.bytes[i + 2]]
}

fn page(lines: &[&str], strokes: &[Stroke]) -> Thumbnail {
    let lines: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    of_page(7, SIZE, &lines, &|y| y, strokes.iter())
}

#[test]
fn a_picture_is_one_the_phone_takes_whatever_the_shape_is() {
    for (w, h) in [(1000.0, 754.0), (1.0, 100_000.0), (100_000.0, 1.0), (0.0, 0.0), (300.0, 300.0)] {
        let t = Picture::of(Rect { x: 0.0, y: 0.0, w, h }, PAPER).done(3);
        assert!(t.width >= 1 && t.height >= 1 && t.width <= MAX_THUMBNAIL_SIDE && t.height <= MAX_THUMBNAIL_SIDE, "{w} x {h}: {} x {}", t.width, t.height);
        assert_eq!(t.bytes.len(), usize::from(t.width) * usize::from(t.height) * 4);
        let frame = azul_review_link::frame::Frame::Thumbnail(t);
        assert!(azul_review_link::wire::encode(&frame).is_ok(), "{w} x {h}");
    }
    let t = page(&[], &[]);
    assert!(t.width > 180 && t.height > 130, "as large as it may be: {} x {}", t.width, t.height);
    assert!((f32::from(t.width) / f32::from(t.height) - SIZE.0 / SIZE.1).abs() < 0.03);
}

#[test]
fn a_line_is_dark_where_it_has_words_and_paper_where_it_has_none() {
    let t = page(&["", "fn main() {", "        let answer = 42;"], &[]);
    let row = |n: f32| PAGE_PAD + n * LINE_H + LINE_H / 2.0;
    assert_eq!(at(&t, CODE_X + 40.0, row(0.0)), PAPER, "an empty line");
    assert_ne!(at(&t, CODE_X + 30.0, row(1.0)), PAPER);
    assert_eq!(at(&t, CODE_X + 15.0, row(2.0)), PAPER, "the indent");
    assert_ne!(at(&t, CODE_X + 9.0 * CHAR_W, row(2.0)), PAPER);
    assert_eq!(at(&t, CODE_X + 60.0 * CHAR_W, row(2.0)), PAPER, "after its end");
}

#[test]
fn ink_has_the_colour_of_its_pen_and_lies_where_it_was_drawn() {
    let t = page(&[], &[stroke(Semantic::Issue, &[(200.0, 300.0), (600.0, 300.0)])]);
    let [r, g, b] = at(&t, 400.0, 300.0);
    assert!(r > 180 && g < 100 && b < 100, "red: {r} {g} {b}");
    assert_eq!(at(&t, 400.0, 400.0), PAPER);
    // over itself a marker is no darker
    let once = at(&page(&[], &[stroke(Semantic::Scope, &[(200.0, 300.0), (600.0, 300.0)])]), 400.0, 300.0);
    let twice = at(&page(&[], &[stroke(Semantic::Scope, &[(200.0, 300.0), (600.0, 300.0), (200.0, 300.0)])]), 400.0, 300.0);
    assert_eq!(once, twice);
}

#[test]
fn points_that_are_nowhere_or_far_away_harm_nothing() {
    let wild = [(f32::NAN, 1.0), (f32::INFINITY, 5.0), (-1.0e30, 1.0e30), (1.0e30, -1.0e30), (500.0, 500.0)];
    let t = page(&["x"], &[stroke(Semantic::Praise, &wild)]);
    assert_eq!(t.bytes.len(), usize::from(t.width) * usize::from(t.height) * 4);
}

#[test]
fn a_picture_is_sent_when_it_is_another_one_and_not_more_than_twice_a_second() {
    let (one, two) = (Key::Board { id: 1, revision: 1 }, Key::Board { id: 1, revision: 2 });
    let mut shown = Shown::default();
    assert_eq!(shown.due(&one, 0), Due::Draw(1), "the first at once, and never the number 0");
    shown.sent(one.clone(), 1, 0);
    assert_eq!(shown.due(&one, 10_000), Due::Same(1));
    assert_eq!(shown.due(&two, EVERY_MS - 1), Due::Later(1), "the same board with a little more on it: its picture stands until then");
    assert_eq!(shown.due(&Key::Board { id: 2, revision: 1 }, EVERY_MS - 1), Due::Later(0), "another board has none yet");
    assert_eq!(shown.due(&two, EVERY_MS), Due::Draw(2));
    shown.sent(two, u32::MAX, EVERY_MS);
    assert_eq!(shown.due(&one, 2 * EVERY_MS), Due::Draw(1));
    // the companion was switched off and on: the new host has no picture, and the numbers go on
    shown.sent(one.clone(), 7, 3 * EVERY_MS);
    shown.forget();
    assert_eq!(shown.due(&one, 3 * EVERY_MS), Due::Draw(8));
}

#[test]
fn a_board_shows_its_cutouts_and_arrows_in_their_places() {
    use std::sync::Arc;

    use crate::whiteboard::{CutoutDraft, CutoutImage, End, Source};
    let source = || Source { rev: String::new(), sha256: String::new(), file: "a.rs".to_string(), page: 0, first_line: 1, last_line: 2, shape: Vec::new(), file_hash: 1, range_hash: 2, lines: Vec::new() };
    let area = Rect { x: 100.0, y: 0.0, w: 1000.0, h: 754.0 };
    let mut board = Board::new();
    assert!(of_board(4, area, &board).bytes.chunks_exact(4).all(|p| p[..3] == PAPER), "an empty board is paper");
    // a green picture in the upper left, one that is still being drawn in the lower right, an arrow from the one to the other
    let green = CutoutImage { width: 200, height: 200, scale: 1.0, rgba: [0, 160, 0, 255].repeat(200 * 200), png: Vec::new() };
    let one = board.add_cutout(CutoutDraft::ready(Pt::new(100.0, 0.0), Arc::new(green), source())).expect("room");
    let two = board.add_cutout(CutoutDraft::pending(Pt::new(900.0, 554.0), crate::whiteboard_geom::Size::new(200.0, 200.0), source())).expect("room");
    board.add_arrow(End::item(one), End::item(two), 0.0, "").expect("an arrow");
    let t = of_board(4, area, &board);
    assert_eq!(at(&t, 100.0, 100.0), [0, 160, 0]);
    assert_eq!(at(&t, 900.0, 650.0), [255, 255, 255]);
    assert_eq!(at(&t, 500.0, 100.0), PAPER);
    let middle = (460..540).any(|x| at(&t, x as f32, 377.0) != PAPER);
    assert!(middle, "the arrow goes through the middle");
}
