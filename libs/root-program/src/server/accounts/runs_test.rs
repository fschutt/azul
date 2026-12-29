use super::super::bed::{login, Bed};
use super::*;

#[test]
fn the_user_of_a_line_of_root_is_read() {
    assert_eq!(user_of("*/5 * * * *  deploy /srv/run"), Some("deploy"));
    assert_eq!(user_of("@daily deploy /srv/run"), Some("deploy"));
    for line in ["", "# * * * * deploy", "PATH=/bin", "@daily"] {
        assert_eq!(user_of(line), None, "{line}");
    }
}

#[test]
fn the_mark_of_systemd_has_plain_signs_only() {
    let person = |name: &str| Person { login: login(name), account: azlin_orders::server::Account { user: 1001, group: 1001 }, home: "/".to_string() };
    assert_eq!(linger_file(&person("deploy")), Path::new("/var/lib/systemd/linger/deploy"));
    assert_eq!(linger_file(&person("CORP\\j\u{fc}rgen")), Path::new("/var/lib/systemd/linger/CORP\\x5cj\\xc3\\xbcrgen"));
}

/// Others than root write in the folders of cron. A link in the place of such a folder is not followed.
#[test]
fn a_link_in_the_place_of_a_folder_is_not_followed() {
    let bed = Bed::new("accounts-jobs-link");
    let person = Person { login: login("clara"), account: azlin_orders::server::Account { user: 1001, group: 1001 }, home: "/home/clara".to_string() };
    assert_eq!(jobs(bed.place(), &person), Ok(vec![]));
    std::os::unix::fs::symlink(bed.at("/home/clara"), bed.at("/var/spool/cron/atjobs")).unwrap();
    assert_eq!(jobs(bed.place(), &person), Err(No::Runs));
}
