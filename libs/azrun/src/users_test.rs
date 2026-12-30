use super::*;
use crate::testkit::Scratch;

/// A range of `count` numbers from 5 000 000 on, for a runner with the user of this test.
fn numbers(count: u32) -> Numbers {
    Numbers { user: rustix::process::getuid().as_raw(), group: rustix::process::getgid().as_raw(), first: 5_000_000, count }
}

fn open(home: &Path, numbers: Numbers) -> Users {
    Users::open(home, Began::With(numbers)).unwrap()
}

fn number(users: &Users, site: &str) -> u32 {
    match users.of(site).unwrap() {
        SiteUser::Own { user, group } if user == group => user,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_site_keeps_its_number_and_no_other_site_gets_it() {
    let scratch = Scratch::new("users");
    let home = scratch.path();
    let users = open(home, numbers(100));
    let first = number(&users, "one.example");
    assert_eq!([first, number(&users, "two.example"), number(&users, "one.example")], [5_000_001, 5_000_002, first]);
    // The number stands on the disk by the time it is given.
    assert_eq!(fs::read_to_string(home.join("users")).unwrap(), "5000001 one.example\n5000002 two.example\n");
    // The next start of the runner. Both sites are gone by then, and a new one comes.
    let users = open(home, numbers(100));
    assert_eq!([number(&users, "three.example"), number(&users, "two.example")], [5_000_003, 5_000_002]);
    assert_eq!((users.word(), users.is_of_a_site(first), users.is_of_a_site(numbers(100).user)), (words::Users::Each, true, false));
}

/// The first number compiles for all sites, so no site gets it.
#[test]
fn a_full_range_refuses_the_next_site_by_name() {
    let scratch = Scratch::new("users");
    let users = open(scratch.path(), numbers(3));
    assert_eq!(users.compiler(), SiteUser::Own { user: 5_000_000, group: numbers(3).group });
    assert_eq!(["one.example", "two.example"].map(|site| number(&users, site)), [5_000_001, 5_000_002]);
    for users in [users, open(scratch.path(), numbers(3))] {
        let why = users.of("three.example").unwrap_err();
        assert!(why.starts_with("three.example gets no user of its own: each of the 2 numbers"), "{why}");
        assert_eq!(number(&users, "two.example"), 5_000_002, "the ones before it go on");
    }
}

/// The home came back from a backup of Monday, and the folder of a site of Tuesday is still there: its number is not free, although the list does not have it.
#[test]
fn a_number_that_owns_a_folder_is_not_given_again() {
    let own = rustix::process::getuid().as_raw();
    for (place, steps) in PLACES {
        let scratch = Scratch::new("users");
        let folder = ["tuesday.example", "v3", "uploads"][3 - steps..].iter().fold(scratch.path().join(place), |above, name| above.join(name));
        fs::create_dir_all(&folder).unwrap();
        // The folder belongs to the user of this test, so the range is laid around that one.
        let range = Numbers { first: own.saturating_sub(5), count: 100, ..numbers(0) };
        assert_eq!(folders(scratch.path()).map(|(path, _)| path).collect::<Vec<PathBuf>>(), [folder]);
        assert_eq!(number(&open(scratch.path(), range), "wednesday.example"), own + 1, "{place}");
    }
}

#[test]
fn a_list_that_is_not_whole_ends_the_start() {
    let scratch = Scratch::new("users");
    for (text, says) in [
        ("5000001 one.example", "whole line"),
        ("5000001\n", "line 1"),
        ("5000001 one.example\nx two.example\n", "line 2 of the list of the users of the sites: this is no number"),
        ("5000001 one.example\n5000001 two.example\n", "twice"),
        ("5000001 one.example\n5000002 one.example\n", "twice"),
        ("5000001 \n", "twice"),
        ("5000000 one.example\n", "not one for a site"),
        ("5000100 one.example\n", "not one for a site"),
        ("0 one.example\n", "not one for a site"),
    ] {
        fs::write(scratch.path().join("users"), text).unwrap();
        let why = Users::open(scratch.path(), Began::With(numbers(100))).unwrap_err();
        assert!(why.contains(says), "{text:?}: {why}");
    }
}

/// The list cannot be written: the site gets no number, because the next start would give it to another one.
#[test]
fn a_number_that_is_not_written_down_is_not_given() {
    let scratch = Scratch::new("users");
    let users = open(scratch.path(), numbers(100));
    fs::create_dir(scratch.path().join("users")).unwrap();
    assert!(users.of("one.example").unwrap_err().starts_with("one.example gets no user of its own: "));
    fs::remove_dir(scratch.path().join("users")).unwrap();
    assert_eq!(number(&users, "one.example"), 5_000_002, "a number that may stand on the disk is not tried again");
}

#[test]
fn without_a_range_every_site_has_the_user_of_the_runner() {
    let scratch = Scratch::new("users");
    let users = Users::open(scratch.path(), Began::AsOne).unwrap();
    assert_eq!((users.of("one.example"), users.compiler(), users.word()), (Ok(SiteUser::Runner), SiteUser::Runner, words::Users::One));
    assert!(!users.is_of_a_site(numbers(1).user) && !scratch.path().join("users").exists());
    let folder = scratch.path().join("mounts/one.example/uploads");
    SiteUser::Runner.folder(&folder).unwrap();
    fs::create_dir(folder.join("2026")).unwrap();
    fs::write(folder.join("a"), "a").unwrap();
    let _as = SiteUser::Runner.put_on().unwrap();
    SiteUser::Runner.remove(&folder).unwrap();
    SiteUser::Runner.remove(&folder).unwrap();
    assert!(!folder.exists());
}

/// All that lies in the folders of the sites goes back, at each depth. A link goes itself, and what it leads to is left alone: an app may have made it.
#[test]
fn everything_of_the_sites_goes_back_and_no_link_is_followed() {
    let scratch = Scratch::new("users-back");
    let home = scratch.path().join("home");
    let outside = scratch.path().join("outside");
    fs::create_dir_all(outside.join("deep")).unwrap();
    for folder in ["mounts/one.example/uploads/2026/12", "previews/one.example/v3/uploads", "apps/one.example/v3/own/code", "logs"] {
        fs::create_dir_all(home.join(folder)).unwrap();
    }
    fs::write(home.join("mounts/one.example/uploads/2026/12/a"), "a").unwrap();
    std::os::unix::fs::symlink(&outside, home.join("mounts/one.example/uploads/link")).unwrap();
    // The user of this test plays the site as well as the runner, because nobody but root gives a file to somebody else.
    let own = rustix::process::getuid().as_raw();
    let range = Numbers { first: own, count: 1, ..numbers(0) };
    // uploads, 2026, 12, a and link; uploads of the preview; own and code
    assert_eq!(give_back(&home, range), Ok(8));
    // Without a file of a site there is no work.
    assert_eq!(give_back(&home, numbers(10)), Ok(0));
    // The disk of a site behind a link that the administrator made in the place of its folder.
    std::os::unix::fs::symlink(&outside, home.join("mounts/one.example/disk")).unwrap();
    assert_eq!(give_back(&home, range), Ok(10), "the folder behind it and the one in it");
}

/// What cannot be given back is named, and the rest goes back all the same.
#[test]
fn a_folder_that_stays_is_named_and_stops_no_other_one() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let scratch = Scratch::new("users-back");
    let closed = scratch.path().join("mounts/one.example/closed\nAZ-RESULT=done");
    fs::create_dir_all(&closed).unwrap();
    fs::create_dir_all(scratch.path().join("mounts/two.example/uploads")).unwrap();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
    let range = Numbers { first: rustix::process::getuid().as_raw(), count: 1, ..numbers(0) };
    let why = give_back(scratch.path(), range).unwrap_err();
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(why.starts_with("1 files or folders of the sites could not be given back") && why.contains("closed") && !why.contains('\n'), "{why}");
}

/// The folder of somebody else is no reason to refuse: only a number of the sites says that this server had a user for each.
#[test]
fn one_user_for_all_is_refused_while_a_folder_belongs_to_a_site() {
    let scratch = Scratch::new("users-one");
    assert_eq!(one_for_all(&scratch.path().join("none")), Ok(()));
    let folder = scratch.path().join("mounts/one.example/uploads");
    fs::create_dir_all(&folder).unwrap();
    assert_eq!(one_for_all(scratch.path()), Ok(()));
    if !rustix::process::geteuid().is_root() {
        return;
    }
    std::os::unix::fs::chown(&folder, Some(1000), Some(1000)).unwrap();
    assert_eq!(one_for_all(scratch.path()), Ok(()));
    std::os::unix::fs::chown(&folder, Some(range::OF_SITES.0 + 7), None).unwrap();
    let why = one_for_all(scratch.path()).unwrap_err();
    assert!(why.contains("belongs to the user 1900000007") && why.contains("find mounts/*/*/ old/*/*/ ") && why.contains("apps/*/*/*/ -uid +1899999999 -uid -2096608000 -exec chown -h "), "{why}");
}

/// Every app is in the group of the runner, and the logs name the visitors of all sites.
#[test]
fn no_app_may_go_into_the_logs() {
    let scratch = Scratch::new("users");
    fs::create_dir(scratch.path().join("logs")).unwrap();
    fs::set_permissions(scratch.path().join("logs"), fs::Permissions::from_mode(0o755)).unwrap();
    let _users = open(scratch.path(), numbers(100));
    assert_eq!(fs::metadata(scratch.path().join("logs")).unwrap().mode() & 0o777, 0o700);
}

/// A runner that has a range and lost its rights must not go on with the files of a site as itself.
#[test]
fn without_the_right_for_it_nobody_works_as_a_site() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let scratch = Scratch::new("users");
    let site = SiteUser::Own { user: 5_000_001, group: 5_000_001 };
    assert!(site.put_on().is_err());
    let folder = scratch.path().join("mounts/one.example/uploads");
    assert!(site.folder(&folder).is_err(), "the folder cannot be given away");
    fs::write(folder.join("a"), "a").unwrap();
    assert!(site.remove(&folder).is_err() && folder.join("a").exists());
}

/// The version does not start as the runner when the sites have users: that would be more than a site may do.
#[test]
fn a_version_without_its_user_does_not_start() {
    let mut rig = crate::testkit::rig(crate::testkit::test_limits());
    fs::create_dir_all(&rig.ctx.home).unwrap();
    let users = open(&rig.ctx.home, numbers(100));
    std::sync::Arc::get_mut(&mut rig.ctx).unwrap().users = users;
    let plan = crate::testkit::plan(&rig, 1, "", "");
    assert_eq!(plan.user, SiteUser::Runner);
    let why = crate::instance::Instance::start(plan, &rig.ctx, &rig.site, Vec::new()).map(drop).unwrap_err();
    assert!(why.contains("has no user of its own"), "{why}");
}
