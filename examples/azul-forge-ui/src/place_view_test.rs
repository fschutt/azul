//! The place as a page: every screen builds, the question has a button for each account, a failure
//! shows the strip and its sentence. Only the shape is checked here; the pictures are looked at in
//! the preview.

use azul::prelude::*;
use azul_forge::{error::ForgeError, remote_url::Scheme};

use super::*;
use crate::l10n::in_english;

fn remote() -> azul_forge::remote_url::RemoteRef {
    azul_forge::remote_url::RemoteRef {
        host: String::from("github.com"),
        segments: vec![String::from("acme"), String::from("payments-api")],
        scheme: Scheme::Https,
    }
}

fn bound() -> Bound {
    Bound::new(&RefAny::new(0_u8), |_, _, _| Update::DoNothing)
}

#[test]
fn every_screen_builds_under_the_tabs() {
    let _words = in_english();
    let bare = tabs_dom(RepoTab::Code, &bound()).node_count();
    for screen in [
        Screen::Code,
        Screen::Commits,
        Screen::Commit,
        Screen::Issues,
        Screen::Pulls,
        Screen::Issue(7),
        Screen::Pull(9),
        Screen::Actions,
    ] {
        let mut place = Place::new(remote());
        place.screen = screen;
        for wide in [true, false] {
            let dom = place_dom(&place, 0, wide, &bound());
            assert!(dom.node_count() > bare, "{screen:?} wide={wide}");
        }
    }
}

#[test]
fn the_tabs_are_the_four_with_screens() {
    let _words = in_english();
    // At least a node for each pill, and the row itself.
    assert!(tabs_dom(RepoTab::Issues, &bound()).node_count() > TABS.len());
}

#[test]
fn the_question_has_a_button_for_each_account() {
    let _words = in_english();
    let mut place = Place::new(remote());
    let one = AccountId::of("github.com", "mia-work");
    let two = AccountId::of("github.com", "mia-home");
    place.ask = Some(vec![one.clone()]);
    let with_one = place_dom(&place, 0, true, &bound()).node_count();
    place.ask = Some(vec![one, two]);
    let with_two = place_dom(&place, 0, true, &bound()).node_count();
    assert!(with_two > with_one);
}

#[test]
fn a_failure_shows_instead_of_the_views() {
    let _words = in_english();
    let mut place = Place::new(remote());
    let views = place_dom(&place, 0, true, &bound()).node_count();
    place.problem = Some(ForgeError::Unauthorized);
    let failed = place_dom(&place, 0, true, &bound()).node_count();
    assert_ne!(views, failed);
}

#[test]
fn the_login_is_the_part_after_the_host() {
    assert_eq!(login_of(&AccountId::of("github.com", "Mia-K")), "mia-k");
}
