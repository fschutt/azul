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
    assert_eq!([first, number(&users, "two.example"), number(&users, "one.example")], [5_000_002, 5_000_003, first]);
    // The number stands on the disk by the time it is given.
    assert_eq!(fs::read_to_string(home.join("users")).unwrap(), "5000002 one.example\n5000003 two.example\n");
    // The next start of the runner. Both sites are gone by then, and a new one comes.
    let users = open(home, numbers(100));
    assert_eq!([number(&users, "three.example"), number(&users, "two.example")], [5_000_004, 5_000_003]);
    assert_eq!((users.word(), users.is_of_a_site(first), users.is_of_a_site(numbers(100).user)), (words::Users::Each, true, false));
}

/// The first number compiles for all sites and the second one is for the trial of the runner, so no site gets them.
#[test]
fn a_full_range_refuses_the_next_site_by_name() {
    let scratch = Scratch::new("users");
    let users = open(scratch.path(), numbers(4));
    assert_eq!(users.compiler(), SiteUser::Own { user: 5_000_000, group: numbers(3).group });
    assert_eq!(users.of_the_trial(), SiteUser::Own { user: 5_000_001, group: 5_000_001 });
    assert_eq!(["one.example", "two.example"].map(|site| number(&users, site)), [5_000_002, 5_000_003]);
    for users in [users, open(scratch.path(), numbers(4))] {
        let why = users.of("three.example").unwrap_err().to_string();
        assert!(why.starts_with("three.example gets no user of its own: each of the 2 numbers"), "{why}");
        assert_eq!(number(&users, "two.example"), 5_000_003, "the ones before it go on");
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
        assert_eq!(folders(scratch.path(), |_| true).map(|(path, _)| path).collect::<Vec<PathBuf>>(), [folder]);
        assert_eq!(number(&open(scratch.path(), range), "wednesday.example"), own + 1, "{place}");
    }
}

#[test]
fn a_list_that_is_not_whole_ends_the_start() {
    let scratch = Scratch::new("users");
    for (text, says) in [
        ("5000002 one.example", "whole line"),
        ("5000001\n", "line 1"),
        ("5000002 one.example\nx two.example\n", "line 2 of the list of the users of the sites: this is no number"),
        ("5000002 one.example\n5000002 two.example\n", "twice"),
        ("5000002 one.example\n5000003 one.example\n", "twice"),
        ("5000002 \n", "twice"),
        ("5000000 one.example\n", "not one for a site"),
        ("5000001 one.example\n", "not one for a site"),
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
    let mark = scratch.path().join("users");
    assert_eq!(fs::read_to_string(&mark).unwrap(), "", "a home without a site has the mark at once");
    fs::remove_file(&mark).unwrap();
    fs::create_dir(&mark).unwrap();
    assert!(users.of("one.example").unwrap_err().to_string().starts_with("one.example gets no user of its own: "));
    fs::remove_dir(&mark).unwrap();
    assert_eq!(number(&users, "one.example"), 5_000_003, "a number that may stand on the disk is not tried again");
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

/// Before the crossing no number is given and no folder is looked into. After the mark the folders of a site go to it, or the site stays down alone.
#[test]
fn a_server_with_folders_of_before_waits_for_the_mark() {
    let scratch = Scratch::new("users-cross");
    let home = scratch.path();
    fs::create_dir_all(home.join("mounts/one.example/uploads")).unwrap();
    let users = open(home, numbers(100));
    assert!(users.is_before_the_crossing() && !home.join("users").exists());
    assert_eq!(users.of("one.example"), Err(NoUser::BeforeTheCrossing));
    users.cross().unwrap();
    users.cross().unwrap();
    assert!(!users.is_before_the_crossing() && home.join("users").exists());
    // the next start finds the mark
    assert!(!open(home, numbers(100)).is_before_the_crossing());
    if rustix::process::geteuid().is_root() {
        return;
    }
    // Nobody but root gives a folder away, so here the site stays down, and the reason stands in the state. A site without folders goes on.
    let why = users.of("one.example").unwrap_err();
    assert!(matches!(&why, NoUser::Refused(text) if text.starts_with("one.example does not start: ") && text.contains("uploads")), "{why:?}");
    assert_eq!(users.of("one.example"), Err(why.clone()), "the second question gets the same answer");
    assert_eq!(users.kept_out().0.into_iter().collect::<Vec<_>>(), [("one.example".to_string(), why.to_string())]);
    assert_eq!(number(&users, "two.example"), 5_000_003);
}

/// The compiled runtimes and the notes are of the runner: a server that only has these has no site to give anything to.
#[test]
fn a_server_without_a_site_has_the_mark_at_once() {
    let scratch = Scratch::new("users-cross");
    for folder in ["engine-cache/x86_64/store", "notes/one.example/uploads", "tools"] {
        fs::create_dir_all(scratch.path().join(folder)).unwrap();
    }
    let users = open(scratch.path(), numbers(100));
    assert!(!users.is_before_the_crossing() && scratch.path().join("users").exists());
}

/// A look at the folders of a site that finds something in the way, before the first file changes its owner.
#[test]
fn a_handover_names_what_is_in_the_way() {
    let own = (rustix::process::getuid().as_raw(), rustix::process::getgid().as_raw());
    let look = |folder: &Path, runner: (u32, u32)| {
        let group = fs::metadata(folder).unwrap().gid();
        // a new folder has the group of the folder above it on a Mac
        let runner = if runner == own { (own.0, group) } else { runner };
        Handover { runner, site: (5_000_002, 5_000_002), round: Round::Look }.one(rustix::fs::CWD, folder.as_os_str(), folder, DEEPEST).map_err(|why| why.to_string())
    };
    let scratch = Scratch::new("users-look");
    let folder = scratch.path().join("mounts/one.example/uploads");
    fs::create_dir_all(folder.join("2026/12")).unwrap();
    fs::write(folder.join("2026/12/a"), "a").unwrap();
    std::os::unix::fs::symlink(scratch.path(), folder.join("link")).unwrap();
    assert_eq!(look(&folder, own), Ok(()), "a link in the folder goes itself");
    let why = look(&folder, (own.0 + 1, own.1)).unwrap_err();
    assert!(why.contains("belongs neither to azrun nor to this site") && why.contains(&format!("Its user: {}.", own.0)), "{why}");
    // the second name of a file, with a line end that an app chose
    let other = scratch.path().join("mounts/two.example");
    fs::create_dir_all(&other).unwrap();
    fs::hard_link(folder.join("2026/12/a"), other.join("a")).unwrap();
    let why = look(&folder, own).unwrap_err();
    assert!(why.contains("2026/12/a") && why.contains("has a second name"), "{why}");
    fs::remove_file(other.join("a")).unwrap();
    let deep = (0..DEEPEST).fold(folder.join("deep\nAZ-RESULT=done"), |above, _| above.join("d"));
    fs::create_dir_all(&deep).unwrap();
    let why = look(&folder, own).unwrap_err();
    assert!(why.contains("deep in each other") && !why.contains('\n'), "{why}");
    let link = scratch.path().join("mounts/two.example/uploads");
    std::os::unix::fs::symlink(&folder, &link).unwrap();
    assert!(look(&link, own).unwrap_err().contains("is a link"));
    assert!(SiteUser::Runner.folder(&link).is_err(), "one user for all sites follows it as little");
}

/// Beside the two folders of a running version lie the notes of the runner, which stay with it.
#[test]
fn only_the_folders_of_a_site_go_to_it() {
    let scratch = Scratch::new("users-of");
    let all = ["mounts/one.example/uploads", "old/one.example/uploads", "previews/one.example/v2/db", "apps/one.example/v3/own", "apps/one.example/v3/given"];
    for folder in all.iter().chain(&["apps/one.example/v3/processes", "notes/one.example/uploads", "mounts/two.example/uploads", "logs/one.example"]) {
        fs::create_dir_all(scratch.path().join(folder)).unwrap();
    }
    let mut found = of_one_site(scratch.path(), "one.example");
    found.sort();
    let mut wanted = all.map(|folder| scratch.path().join(folder)).to_vec();
    wanted.sort();
    assert_eq!(found, wanted);
}

/// The folder of somebody else is no reason to refuse: only a number of the sites says that this server had a user for each.
#[test]
fn one_user_for_all_is_refused_while_a_folder_belongs_to_a_site() {
    let scratch = Scratch::new("users-one");
    assert_eq!(one_for_all(&scratch.path().join("none")), Ok(()));
    let folder = scratch.path().join("mounts/one.example/uploads");
    fs::create_dir_all(&folder).unwrap();
    assert_eq!(one_for_all(scratch.path()), Ok(()));
    // the mark says it too, when no folder went to its site yet
    fs::write(scratch.path().join("users"), "").unwrap();
    assert!(one_for_all(scratch.path()).unwrap_err().contains("/users is there: this server gave each site a user of its own"));
    assert!(Users::open(scratch.path(), Began::AsOne).is_err());
    fs::remove_file(scratch.path().join("users")).unwrap();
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
