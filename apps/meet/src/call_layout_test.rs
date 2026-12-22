use super::*;

const AREA: Rect = Rect::new(16.0, 56.0, 1068.0, 576.0);
const PHONE: Rect = Rect::new(0.0, 0.0, 411.0, 760.0);

fn want(stage: bool, tiles: usize, me: bool, phone: bool) -> Wanted {
    Wanted { stage, tiles, me, corner: None, phone }
}

/// Every box lies in `area` and no two of `rects` overlap.
fn sound(area: Rect, rects: &[Rect]) {
    let near = 0.01;
    for (i, r) in rects.iter().enumerate() {
        assert!(r.w > 0.0 && r.h > 0.0, "{r:?}");
        assert!(r.x >= area.x - near && r.y >= area.y - near, "{r:?} in {area:?}");
        assert!(r.right() <= area.right() + near && r.bottom() <= area.bottom() + near, "{r:?} in {area:?}");
        for other in &rects[..i] {
            let apart = r.x >= other.right() - near
                || other.x >= r.right() - near
                || r.y >= other.bottom() - near
                || other.y >= r.bottom() - near;
            assert!(apart, "{r:?} over {other:?}");
        }
    }
}

#[test]
fn alone_this_side_is_the_one_large_tile() {
    let plan = place(AREA, want(false, 0, true, false));
    let me = plan.me.expect("this side");
    assert!(!plan.me_floats && plan.tiles.is_empty());
    assert!((me.h - AREA.h).abs() < 0.01 && (me.w / me.h - WIDEST).abs() < 0.01, "{me:?}");
    assert!((me.x - AREA.x - (AREA.w - me.w) / 2.0).abs() < 0.01, "in the middle");
    assert_eq!(place(PHONE, want(false, 0, true, true)).me, Some(PHONE), "a phone's is the whole screen");
}

#[test]
fn with_one_other_the_other_is_large_and_this_side_stands_in_the_corner() {
    let plan = place(AREA, want(false, 1, true, false));
    let me = plan.me.expect("this side");
    assert!(plan.me_floats && plan.tiles.len() == 1);
    assert!(me.w < plan.tiles[0].w / 3.0);
    assert!(me.right() <= AREA.right() && me.bottom() <= AREA.bottom() && me.x > AREA.x + AREA.w / 2.0);
}

#[test]
fn every_number_of_people_has_boxes_of_one_size_that_do_not_overlap() {
    for n in 1..=60 {
        let plan = place(AREA, want(false, n, true, false));
        let mut all = plan.tiles.clone();
        all.extend(plan.more.map(|(r, _)| r));
        all.extend(plan.me.filter(|_| !plan.me_floats));
        sound(AREA, &all);
        assert_eq!(plan.tiles.len() + plan.more.map_or(0, |(_, left)| left), n, "nobody is lost of {n}");
        assert!(all.iter().all(|r| (r.w - all[0].w).abs() < 0.01), "one size for {n}");
        assert!(n <= 4 || all[0].w >= MIN_TILE_W, "{n}: {:?}", all[0]);
        let phone = place(PHONE, want(false, n, true, true));
        let mut all = phone.tiles.clone();
        all.extend(phone.more.map(|(r, _)| r));
        sound(PHONE, &all);
        all.extend(phone.me.filter(|_| !phone.me_floats));
        sound(PHONE, &all);
        assert!(all.len() <= PHONE_TILES);
    }
}

#[test]
fn with_more_than_one_other_this_side_is_a_tile_of_the_grid() {
    for n in 2..=8 {
        let plan = place(AREA, want(false, n, true, false));
        let me = plan.me.expect("this side");
        assert!(!plan.me_floats, "{n}");
        assert!((me.w - plan.tiles[0].w).abs() < 0.01 && plan.more.is_none(), "{n}: as large as the others");
    }
}

#[test]
fn the_own_tile_in_the_corner_covers_no_name_no_hand_and_no_sign() {
    for (area, phone) in [(AREA, false), (PHONE, true), (Rect::new(16.0, 56.0, 700.0, 500.0), false), (Rect::new(0.0, 0.0, 320.0, 560.0), true)] {
        let mut floated = 0;
        for n in 1..=30 {
            let plan = place(area, Wanted { corner: Some(true), ..want(false, n, true, phone) });
            let me = plan.me.expect("this side");
            if !plan.me_floats {
                continue;
            }
            floated += 1;
            for t in &plan.tiles {
                let name = Rect::new(t.x, t.bottom() - NAME_H, t.w * NAME_PART, NAME_H);
                let signs = Rect::new(t.right() - SIGNS, t.y, SIGNS, SIGNS);
                assert!(!meet(me, name) && !meet(me, signs), "{n}: {me:?} over {t:?}");
            }
            assert!(plan.more.is_none_or(|(r, _)| !meet(me, r)));
        }
        assert!(floated >= 1, "beside one other it always finds a corner: {area:?}");
        assert!(place(area, want(false, 1, true, phone)).me_floats);
    }
    let chosen = place(AREA, Wanted { corner: Some(false), ..want(false, 1, true, false) });
    assert!(!chosen.me_floats && chosen.tiles[0].w == chosen.me.unwrap().w, "side by side, as chosen");
}

#[test]
fn the_grid_follows_the_number_of_people() {
    let rows = |n: usize| {
        let mut ys: Vec<i32> = place(AREA, want(false, n, true, false)).tiles.iter().map(|r| r.y as i32).collect();
        ys.dedup();
        ys.len()
    };
    assert_eq!((rows(1), rows(3), rows(5), rows(8)), (1, 2, 2, 3));
}

#[test]
fn a_stage_has_a_filmstrip_that_ends_with_this_side() {
    let plan = place(AREA, want(true, 3, true, false));
    let (stage, me) = (plan.stage.expect("a stage"), plan.me.expect("this side"));
    let mut all = plan.tiles.clone();
    all.push(stage);
    all.push(me);
    sound(AREA, &all);
    assert!(!plan.me_floats && plan.tiles.iter().all(|t| t.y < me.y && t.x > stage.right()));
    // a tall phone has the strip under the stage
    let plan = place(PHONE, want(true, 3, true, true));
    assert!(plan.tiles.iter().all(|t| t.y > plan.stage.unwrap().bottom()));
}

#[test]
fn more_people_than_the_filmstrip_holds_are_counted() {
    let plan = place(AREA, want(true, 20, true, false));
    let (_, left) = plan.more.expect("the rest is counted");
    assert_eq!(plan.tiles.len() + left, 20);
    assert!(plan.me.is_some());
}

#[test]
fn an_area_without_size_places_nothing_outside_it_and_does_not_panic() {
    for (w, h) in [(0.0, 0.0), (-10.0, 5.0), (f32::NAN, 10.0), (1.0, f32::INFINITY)] {
        for n in [0, 1, 7] {
            for stage in [false, true] {
                for phone in [false, true] {
                    let plan = place(Rect::new(0.0, 0.0, w, h), want(stage, n, true, phone));
                    assert!(plan.tiles.iter().all(|r| r.w.is_finite() && r.h.is_finite()));
                }
            }
        }
    }
}

#[test]
fn a_filmstrip_made_to_fit_shows_everyone() {
    for h in (320..1400).step_by(3) {
        for count in 1..=9 {
            let area = Rect::new(16.0, 56.0, 1500.0, h as f32);
            let each = (area.h - GAP * (count as f32 - 1.0)) / count as f32;
            // narrower than the least width: the rest is counted
            if each * WIDEST < 160.0 {
                continue;
            }
            let (_, strip) = with_strip(area, count, false);
            assert_eq!(strip.len(), count, "{count} in {h}");
            sound(area, &strip);
        }
    }
}
