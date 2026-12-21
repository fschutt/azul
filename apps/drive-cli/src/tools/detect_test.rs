use std::path::PathBuf;

use super::sqlite_names;

/// Two databases of one name were given one job: the second install replaced the first.
#[test]
fn databases_of_one_name_get_a_job_and_a_set_each() {
    let files: Vec<PathBuf> = [
        "/srv/blog/db.sqlite3",
        "/srv/shop/db.sqlite3",
        "/srv/notes.db",
        "/x/shop/db.db",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let names = sqlite_names(&files);
    let jobs: Vec<&str> = names.iter().map(|(job, _)| job.as_str()).collect();
    assert_eq!(
        jobs,
        [
            "sqlite-blog-db",
            "sqlite-shop-db",
            "sqlite-notes",
            "sqlite-shop-db-2"
        ]
    );
    assert_eq!(names[0].1, " --set sqlite-blog-db");
    assert_eq!(names[2].1, "", "a name of its own needs no --set");

    // A made name is not the one another file has by itself.
    let files: Vec<PathBuf> = [
        "/srv/blog/db.sqlite3",
        "/srv/shop/db.sqlite3",
        "/x/blog-db.db",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let mut jobs: Vec<String> = sqlite_names(&files)
        .into_iter()
        .map(|(job, _)| job)
        .collect();
    jobs.sort();
    jobs.dedup();
    assert_eq!(jobs.len(), 3, "{jobs:?}");
}
