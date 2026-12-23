use super::*;

#[test]
fn the_report_counts_every_file_and_names_the_ones_to_look_at() {
    let mut fates = Fates::default();
    fates.add(Step::Pictures, "/a.jpg", Fate::Smaller);
    fates.add(Step::Pictures, "/b.gif", Fate::Left(Why::Kind));
    let mut more = Fates::default();
    more.add(Step::Pictures, "/c.png", Fate::Left(Why::TooSmall));
    more.add(Step::Pictures, "/d.png", Fate::Left(Why::TooSmall));
    more.add(Step::Pictures, "/e.jpg", Fate::NotUnderstood);
    more.add(Step::Pictures, "/f.jpg", Fate::Failed(Failure::Memory));
    more.add(Step::Copies, "/index.html", Fate::AlreadySmall);
    fates.extend(more);
    assert_eq!((fates.all(Step::Pictures), fates.all(Step::Texts), fates.count(Step::Pictures, Fate::Left(Why::TooSmall))), (6, 0, 2));
    assert_eq!(
        fates.report(),
        "pictures: 1 smaller, 0 already small, 3 left as they are (1 nothing to do for the kind, 2 too small), 1 not understood, 1 failed (1 not enough memory)\n  not understood or failed: /e.jpg, /f.jpg\ncompressed copies: 0 smaller, 1 already small, 0 left as they are, 0 not understood, 0 failed\n"
    );
    fates.add(Step::Copies, "/a.jpg", Fate::Left(Why::Kind));
    assert_eq!(fates.of_file("/a.jpg"), "pictures: smaller; compressed copies: nothing to do for the kind");
    assert_eq!(fates.of_file("/f.jpg"), "pictures: not enough memory");
    assert_eq!(fates.of_file("/not-here"), "");
    fates.change(Step::Pictures, "/a.jpg", Fate::Left(Why::NoRoom));
    fates.change(Step::Pictures, "/e.jpg", Fate::Smaller);
    assert_eq!((fates.all(Step::Pictures), fates.count(Step::Pictures, Fate::Smaller), fates.count(Step::Pictures, Fate::NotUnderstood)), (6, 1, 0));
    assert_eq!(fates.of_file("/a.jpg"), "pictures: no room in the package; compressed copies: nothing to do for the kind");
    assert!(fates.report().contains("not understood or failed: /f.jpg\n"), "{}", fates.report());
}

#[test]
fn a_long_list_is_cut_and_says_so() {
    let mut fates = Fates::default();
    for n in 0..8 {
        fates.add(Step::Texts, &format!("/{n}.js"), Fate::NotUnderstood);
    }
    assert!(fates.report().ends_with("/0.js, /1.js, /2.js, /3.js, /4.js and 3 more\n"), "{}", fates.report());
}
