use super::*;

#[test]
fn a_box_is_always_seen_whole() {
    let window = (1_000.0, 700.0);
    assert_eq!(placed(At { x: 100.0, y: 100.0 }, 200.0, 300.0, window), (100.0, 100.0));
    assert_eq!(placed(At { x: 950.0, y: 600.0 }, 200.0, 300.0, window), (792.0, 392.0));
    assert_eq!(placed(At { x: -5.0, y: 0.0 }, 200.0, 9_000.0, window), (8.0, 8.0));
}
