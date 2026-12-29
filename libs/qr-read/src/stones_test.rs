use super::{find, Crossing, Line};
use crate::{geometry::Point, picture::Picture, stones::Stone, STONES_MAX};

fn crossings(line: &str) -> Vec<Crossing> {
    let marks: Vec<u8> = line.bytes().map(|b| u8::from(b == b'#')).chain([0]).collect();
    let mut scan = Line::new(marks[0]);
    marks[1..].iter().filter_map(|m| scan.next(*m)).collect()
}

#[test]
fn a_line_through_a_mark_is_one_to_one_to_three_to_one_to_one() {
    assert_eq!(crossings("#.###.#"), [Crossing { left: 0, stone: 2, right: 6 }]);
    assert_eq!(crossings(".##..######..##."), [Crossing { left: 1, stone: 5, right: 13 }]);
    assert!(crossings("#.#.#.#.#").is_empty());
    assert!(crossings("#..#########..##").is_empty(), "the middle is too long");
    assert!(crossings(".........").is_empty());
}

/// A picture with marks of 3 px a module, `step` px apart.
fn marks(across: usize, down: usize, step: usize) -> Picture {
    let (width, height) = (across * step + 10, down * step + 10);
    let mut luma = vec![230_u8; width * height];
    for (i, pixel) in luma.iter_mut().enumerate() {
        let (x, y) = (i % width, i / width);
        if x < 5 || y < 5 || x >= across * step + 5 || y >= down * step + 5 {
            continue;
        }
        let (u, v) = ((x - 5) % step / 3, (y - 5) % step / 3);
        let ring = u.min(v).min(6 - u.min(6)).min(6 - v.min(6));
        if u < 7 && v < 7 && ring != 1 {
            *pixel = 20;
        }
    }
    Picture::new(width, height, &luma)
}

#[test]
fn a_mark_is_found_once_with_its_corners_and_its_middle() {
    let mut picture = marks(1, 1, 40);
    let stones = find(&mut picture);
    assert_eq!(stones.len(), 1);
    let mut corners = stones[0].corners.map(|p| (p.x, p.y));
    corners.sort_unstable();
    assert_eq!(corners, [(5, 5), (5, 25), (25, 5), (25, 25)]);
    assert_eq!((stones[0].center.x, stones[0].center.y), (15, 15));
}

/// The corners of a mark of three pixels a module as they were seen in a picture of the camera, two of them a pixel off. The two other
/// marks of the code are 42 modules away.
#[test]
fn a_corner_that_is_a_pixel_off_does_not_move_the_far_end_of_the_code() {
    let stone = Stone::with_corners([(106, 266), (106, 246), (127, 246), (126, 267)].map(|(x, y)| Point { x, y })).expect("a mark");
    assert_eq!((stone.center.x, stone.center.y), (116, 256));
    for (x, y) in [(242, 256), (116, 383)] {
        let (right, below) = stone.straight(Point { x, y });
        let (near, far) = (right.abs().min(below.abs()), right.abs().max(below.abs()));
        assert!(near < 1.5 && (far - 42.0).abs() < 1.5, "({x}, {y}) is {right} to the right and {below} below");
    }
}

#[test]
fn there_is_an_end_to_the_marks_that_are_looked_at() {
    assert_eq!(find(&mut marks(5, 5, 34)).len(), 25);
    assert_eq!(find(&mut marks(12, 12, 34)).len(), STONES_MAX);
}
