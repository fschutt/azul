use super::*;
use crate::{make_kit, room_at_start, rooms, snapshot, MeetState, Remote, ViewMode};

const DESKTOP: Window = Window { w: 1280.0, h: 800.0, phone: false, left: 0.0, right: 100.0, keyboard: 0.0, text: 1.0 };
const PHONE: Window = Window { w: 411.0, h: 860.0, phone: true, left: 0.0, right: 0.0, keyboard: 0.0, text: 1.0 };

#[test]
fn the_bar_begins_with_the_devices_and_ends_with_leave() {
    let bar = bar_controls(true, false);
    assert_eq!(&bar[..3], [BarControl::Mic, BarControl::Camera, BarControl::Share]);
    assert_eq!(bar.last(), Some(&BarControl::Leave));
    assert!(!bar_controls(false, false).contains(&BarControl::Share), "no button where the system captures no screen");
    assert_eq!(bar_controls(true, true).len(), 5, "a small window has the others behind More");
}

#[test]
fn the_bar_stands_in_the_middle_and_clear_of_the_group_beside_it_in_every_window() {
    for w in [NARROW, 860.0, 960.0, 1100.0, 1280.0, 1920.0] {
        let window = Window { w, ..DESKTOP };
        let (bar, places) = bar_places(&window, &bar_controls(true, false), CORNER);
        assert!(bar.x >= 0.0 && bar.x + bar.w <= w - EDGE - CORNER, "{w}: {bar:?}");
        assert!(places.windows(2).all(|p| p[0].0 + p[0].1 <= p[1].0), "one after the other");
        let last = places.last().unwrap();
        assert!(last.0 + last.1 <= bar.x + bar.w);
    }
    let (bar, _) = bar_places(&DESKTOP, &bar_controls(true, false), CORNER);
    assert!((bar.x + bar.w / 2.0 - DESKTOP.w / 2.0).abs() < 0.5);
    for w in [320.0, 360.0, 411.0] {
        let (bar, _) = bar_places(&Window { w, ..PHONE }, &bar_controls(false, true), 0.0);
        assert!(bar.x >= 0.0 && bar.x + bar.w <= w, "{w}: {bar:?}");
    }
}

#[test]
fn the_stage_shrinks_for_the_panel_on_a_desktop_and_lies_under_it_on_a_phone() {
    let shut = geometry(&DESKTOP, false, 4, false, None, false);
    let open = geometry(&DESKTOP, false, 4, true, None, false);
    let panel = open.panel.expect("a panel");
    assert!(shut.panel.is_none() && open.plan.tiles[0].w < shut.plan.tiles[0].w);
    assert!(open.plan.tiles.iter().all(|t| t.x + t.w <= panel.x));
    let phone = geometry(&PHONE, false, 4, true, None, false);
    assert_eq!(phone.plan, geometry(&PHONE, false, 4, false, None, false).plan);
    assert_eq!(phone.panel.map(|r| r.w), Some(PHONE.w));
}

#[test]
fn one_picture_fills_a_phones_screen_and_the_own_one_stands_over_the_bar() {
    let one = geometry(&PHONE, false, 1, false, None, false);
    assert!(one.bleeds);
    assert_eq!((one.plan.tiles[0].w, one.plan.tiles[0].h), (PHONE.w, PHONE.h));
    let me = one.plan.me.expect("this side");
    assert!(me.y + me.h <= PHONE.h - BOTTOM);
    assert!(!geometry(&PHONE, false, 2, false, None, false).bleeds);
}

#[test]
fn a_sheet_stands_over_the_keyboard() {
    let up = geometry(&Window { keyboard: 300.0, ..PHONE }, false, 1, true, None, false).panel.expect("a sheet");
    assert!(up.y + up.h <= PHONE.h - 300.0 + 0.01);
    for (w, h, keyboard) in [(411.0, 860.0, 300.0), (411.0, 860.0, 420.0), (860.0, 411.0, 210.0), (360.0, 640.0, 0.0)] {
        let sheet = geometry(&Window { w, h, keyboard, ..PHONE }, false, 1, true, None, false).panel.expect("a sheet");
        assert!(sheet.y >= 8.0 && sheet.h >= 60.0, "its title stays on the screen: {w} x {h}, {keyboard}: {sheet:?}");
    }
}

#[test]
fn the_tiles_make_room_for_the_captions() {
    let without = geometry(&DESKTOP, false, 4, false, None, false).plan;
    let with = geometry(&DESKTOP, false, 4, false, None, true).plan;
    let lowest = |plan: &Plan| plan.tiles.iter().chain(plan.me.iter()).map(|r| r.y + r.h).fold(0.0_f32, f32::max);
    assert!(lowest(&with) <= DESKTOP.h - BOTTOM - CAPTIONS && lowest(&without) > DESKTOP.h - BOTTOM - CAPTIONS);
}

#[test]
fn a_long_utterance_shows_its_end_from_a_whole_word_on() {
    assert_eq!(last_words("Short."), "Short.");
    let long = format!("{} the end", "word ".repeat(60).trim_end());
    let shown = last_words(&long);
    assert!(shown.starts_with("\u{2026}word") && shown.ends_with("the end") && shown.chars().count() <= 79, "{shown}");
}

#[test]
fn the_reactions_stand_over_the_name_of_the_tile_under_them() {
    for (window, tiles) in [(DESKTOP, 1), (DESKTOP, 2), (DESKTOP, 6), (PHONE, 0), (PHONE, 1), (PHONE, 3)] {
        for panel in [false, true] {
            let geometry = geometry(&window, false, tiles, panel, None, false);
            let lower_edge = window.h - above_the_names(&window, &geometry, 32.0);
            let names = if geometry.bleeds { window.h - BOTTOM } else { geometry.plan.tiles.iter().filter(|r| r.x < 192.0).map(|r| r.y + r.h).fold(0.0, f32::max) };
            assert!(lower_edge <= names - 48.0 && lower_edge > 0.0, "{tiles} {panel}: {lower_edge} over {names}");
        }
    }
}

/// What the window shows of a call with `others` people, this side sharing its screen.
fn sharing(others: usize, view: ViewMode) -> CallView {
    let mut s = MeetState::new("Ada", make_kit());
    s.room = Some(room_at_start(String::new(), rooms::Relay::Default, "a test"));
    s.remotes = (0..others).map(|i| Remote::new(i as u64 + 1, format!("node-{i}"))).collect();
    s.view = view;
    s.screen_on = true;
    snapshot(&s)
}

#[test]
fn this_sides_shared_screen_is_sent_however_many_people_there_are() {
    let _words = crate::l10n::in_english();
    for (w, h, phone) in [(900.0, 600.0, false), (1280.0, 720.0, false), (1920.0, 1080.0, false), (411.0, 860.0, true), (860.0, 411.0, true)] {
        let window = Window { w, h, phone, ..DESKTOP };
        for others in [1, 3, 6, 12, 40] {
            for mode in [ViewMode::Grid, ViewMode::Speaker] {
                let view = sharing(others, mode);
                let (_, tiles) = split(&view);
                assert!(tiles[0].me && tiles[0].kind() == TileKind::Screen, "it is the first to find a place");
                let geometry = geometry(&window, view.stage.is_some(), tiles.len(), false, None, true);
                let placed = !geometry.plan.tiles.is_empty();
                assert_eq!(screen_without_a_place(&view, &geometry).is_none(), placed, "{w} x {h}, {others}: captured once, there or here");
            }
        }
    }
    // a stage with no filmstrip but this side's own tile
    let view = sharing(3, ViewMode::Speaker);
    let none = Geometry { plan: Plan::default(), panel: None, bleeds: false };
    assert!(screen_without_a_place(&view, &none).is_some_and(|t| t.me));
}

#[test]
fn the_people_without_a_place_are_counted_not_their_tiles() {
    let _words = crate::l10n::in_english();
    let view = sharing(3, ViewMode::Grid);
    let (_, tiles) = split(&view);
    let twice: Vec<&TileView> = tiles.iter().chain(&tiles).copied().collect();
    assert_eq!(without_a_place(&twice, 0).len(), 4, "three others and this side's screen");
    assert_eq!(without_a_place(&tiles, 1).len(), 3);
}
