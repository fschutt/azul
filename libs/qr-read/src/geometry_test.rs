use super::{meet, walk, Perspective, Point};

fn p(x: i32, y: i32) -> Point {
    Point { x, y }
}

#[test]
fn a_walk_goes_straight_and_touches_both_ends() {
    for (from, to, steps) in [
        (p(100, 100), p(100, 200), 101),
        (p(100, 200), p(100, 100), 101),
        (p(300, 100), p(100, 100), 201),
        (p(0, 0), p(9, 4), 10),
        (p(0, 0), p(-4, -9), 10),
        (p(37, 45), p(37, 45), 1),
    ] {
        let seen: Vec<Point> = walk(from, to).collect();
        assert_eq!((seen[0], seen[seen.len() - 1], seen.len()), (from, to, steps));
        assert!(seen.windows(2).all(|w| (w[1].x - w[0].x).abs() <= 1 && (w[1].y - w[0].y).abs() <= 1), "{seen:?}");
    }
}

#[test]
fn lines_meet_where_they_cross_and_parallel_ones_do_not() {
    assert_eq!(meet([p(0, 0), p(10, 0)], [p(5, 5), p(5, 9)]), Some(p(5, 0)));
    assert_eq!(meet([p(0, 0), p(10, 0)], [p(0, 5), p(10, 5)]), None);
    assert_eq!(meet([p(0, 0), p(4000, 1)], [p(0, 1000), p(4000, 1002)]), None, "far beyond every picture");
}

#[test]
fn a_perspective_puts_the_corners_onto_the_corners_and_back() {
    let corners = [p(10, 12), p(90, 20), p(100, 110), p(5, 95)];
    let seen = Perspective::onto(&corners, 7.0, 7.0).expect("a square seen from the side");
    for ((u, v), corner) in [(0.0, 0.0), (7.0, 0.0), (7.0, 7.0), (0.0, 7.0)].into_iter().zip(corners) {
        assert_eq!(seen.map(u, v), Some(corner));
        let (back_u, back_v) = seen.unmap(corner);
        assert!((back_u - u).abs() < 1e-6 && (back_v - v).abs() < 1e-6);
    }
}

#[test]
fn corners_that_are_no_square_have_no_perspective() {
    assert_eq!(Perspective::onto(&[p(0, 0), p(5, 0), p(10, 0), p(20, 0)], 7.0, 7.0), None, "one line");
    assert_eq!(Perspective::onto(&[p(3, 3); 4], 7.0, 7.0), None);
    assert_eq!(Perspective::onto(&[p(0, 0), p(0, 9), p(9, 9), p(9, 0)], 7.0, 7.0), None, "the wrong way round");
    let edge = Perspective([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0]);
    assert_eq!(edge.map(1.0, 0.0), None, "the horizon");
}
