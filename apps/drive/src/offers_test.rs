use azlin_sdt::framework::Framework;
use azul_storage::testing::TempDir;

use super::*;
use crate::{browse::Entry, scene::DriveScene, HOME_ID};

const SITE: Look = Look::Site(Framework::Hugo);

fn found(look: Look, live: Live, jobs: Jobs) -> Found {
    Found { look, jobs, live }
}

/// The window on the folder `name` of the home folder.
fn opened(tmp: &TempDir, name: &str) -> (DriveState, PathBuf) {
    let sandbox = Some(tmp.0.join("sandbox").to_string_lossy().into_owned());
    let mut s = DriveScene { sandbox, ..Default::default() }.into_state().unwrap_or_else(|why| panic!("no state: {why}"));
    go(&mut s, name);
    let folder = website_folder::open_folder(&s).expect("a folder of this computer");
    (s, folder)
}

fn go(s: &mut DriveState, name: &str) {
    s.place = Place::folder(HOME_ID, &format!("{name}/"));
    moved(s);
}

const fn there() -> bool {
    true
}

#[test]
fn a_website_goes_before_the_ci_jobs_and_a_live_one_can_be_rolled_out() {
    assert_eq!(kinds(found(SITE, Live::No, Jobs::Some)), [Kind::Website, Kind::Jobs]);
    assert_eq!(kinds(found(Look::Unnamed, Live::Yes, Jobs::None)), [Kind::Live]);
    // the page of a folder that is no website any more is no offer
    assert_eq!(kinds(found(Look::NoWebsite, Live::Yes, Jobs::Some)), [Kind::Jobs]);
    assert_eq!(kinds(found(Look::Unreadable, Live::No, Jobs::None)), []);
    let goes = |kind: Kind, task: Task| kind.buttons().contains(&Press::Go(task));
    assert!(goes(Kind::Live, Task::RollOut) && goes(Kind::Live, Task::Deploy) && goes(Kind::Website, Task::Deploy));
    assert!(!goes(Kind::Website, Task::RollOut), "there is nothing live to compare it with");
    for kind in [Kind::Website, Kind::Live, Kind::Jobs] {
        assert_eq!(kind.buttons()[0], Press::NotNow);
    }
}

#[test]
fn a_folder_is_offered_for_one_thing_once() {
    let tmp = TempDir::new("azdrive-offers");
    let (mut s, blog) = opened(&tmp, "blog");
    came_with(&mut s, &blog, found(SITE, Live::No, Jobs::Some), there);
    assert_eq!(shown(&s), Some(Kind::Website));
    // the folder is read again
    s.offers.now = None;
    moved(&mut s);
    came_with(&mut s, &blog, found(SITE, Live::No, Jobs::Some), there);
    assert_eq!(shown(&s), None);
    // the next time it opens, the other thing has its turn, and then nothing is left
    for expected in [Some(Kind::Jobs), None] {
        go(&mut s, "letters");
        assert_eq!(shown(&s), None, "the offer stays with its folder");
        go(&mut s, "blog");
        came_with(&mut s, &blog, found(SITE, Live::No, Jobs::Some), there);
        assert_eq!(shown(&s), expected);
    }
    // it was deployed meanwhile
    go(&mut s, "letters");
    go(&mut s, "blog");
    came_with(&mut s, &blog, found(SITE, Live::Yes, Jobs::Some), there);
    assert_eq!(shown(&s), Some(Kind::Live));
}

#[test]
fn not_now_counts_for_the_next_run_and_for_this_folder_alone() {
    let tmp = TempDir::new("azdrive-offers-not-now");
    let (mut s, blog) = opened(&tmp, "blog");
    refuse(&mut s.settings.not_now, &blog, Kind::Website);
    came_with(&mut s, &blog, found(SITE, Live::No, Jobs::None), there);
    assert_eq!(shown(&s), None);
    go(&mut s, "shop");
    let shop = website_folder::open_folder(&s).unwrap();
    came_with(&mut s, &shop, found(SITE, Live::No, Jobs::None), there);
    assert_eq!(shown(&s), Some(Kind::Website));
    // the settings keep it, and not without an end
    let text = serde_json::to_string(&s.settings).unwrap();
    assert_eq!(crate::model::Settings::parse(&text).unwrap().not_now, s.settings.not_now);
    let mut answers = Vec::new();
    for nr in 0..MOST + 5 {
        refuse(&mut answers, Path::new(&format!("/sites/{nr}")), Kind::Jobs);
    }
    assert_eq!((answers.len(), answers[0].folder.as_str()), (MOST, "/sites/404"));
}

#[test]
fn a_look_that_ends_late_offers_nothing_for_another_folder_and_nothing_without_azworkspace() {
    let tmp = TempDir::new("azdrive-offers-late");
    let (mut s, blog) = opened(&tmp, "blog");
    go(&mut s, "letters");
    came_with(&mut s, &blog, found(SITE, Live::No, Jobs::None), there);
    assert_eq!(shown(&s), None);
    go(&mut s, "blog");
    came_with(&mut s, &blog, found(SITE, Live::No, Jobs::None), || false);
    assert_eq!(shown(&s), None);
}

#[test]
fn an_offer_gives_way_to_what_the_person_does() {
    let tmp = TempDir::new("azdrive-offers-calm");
    let (mut s, blog) = opened(&tmp, "blog");
    came_with(&mut s, &blog, found(SITE, Live::No, Jobs::None), there);
    s.entries = vec![Entry { key: "blog/hugo.toml".to_string(), name: "hugo.toml".to_string(), is_folder: false, size: None, modified: None, etag: None, known: true }];
    s.selection.set(vec!["blog/hugo.toml".to_string()]);
    assert_eq!(shown(&s), None, "the selection may lie under it");
    s.selection = crate::model::Selection::default();
    assert_eq!(shown(&s), Some(Kind::Website));
    s.info("Copied 3 files");
    assert_eq!(shown(&s), None);
}
