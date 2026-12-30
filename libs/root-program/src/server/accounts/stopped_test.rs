use std::os::unix::fs::PermissionsExt as _;

use super::super::bed::{claras_list, login, Bed, Unit as Described};
use super::*;
use crate::{
    accounts::{Done, Order},
    Seen,
};

/// The power goes between the list and the move, or between the move back and the list. In both cases the file is where it belongs.
#[test]
fn a_list_with_a_file_that_was_never_moved_is_worked_off() {
    let bed = Bed::new("accounts-stopped-power");
    bed.place().make_folder(Path::new("/var/lib/azlin-root/ended"), 0o700).unwrap();
    let list = claras_list("clara");
    let aside = claras_list("clara").replace(".json", "-0");
    bed.owned.bed.put(&list, &format!(r#"{{"login":"clara","units":[],"lingers":"no","files":[{{"was":"/var/spool/cron/crontabs/clara","is":"{aside}"}}]}}"#));
    bed.claras("/var/spool/cron/crontabs/clara", "hers\n");
    assert_eq!(bed.done(Order::BringBack { account: login("clara") }), Done::Back { stays_away: BTreeSet::new() });
    assert_eq!(bed.text("/var/spool/cron/crontabs/clara"), "hers\n");
    assert!(!bed.has(&list));
}

#[test]
fn a_service_that_does_not_start_again_stays_in_the_list() {
    let bed = Bed::new("accounts-stopped-service");
    bed.server.units.borrow_mut().insert("site.service", Described { user: "clara", file: "enabled", active: "active", started_by: "" });
    let site = BTreeSet::from([Runs::Unit("site.service".into())]);
    assert_eq!(bed.done(Order::End { account: login("clara") }), Done::Ended { stays: Seen::Known(BTreeSet::new()), stopped: Seen::Known(site.clone()) });
    let list = claras_list("clara");
    assert_eq!(fs::metadata(bed.at(&list)).unwrap().permissions().mode() & 0o777, 0o600);
    let back = || bed.done(Order::BringBack { account: login("clara") });
    let site = Done::Back { stays_away: site };
    bed.server.fails.borrow_mut().insert("systemctl enable");
    assert_eq!(back(), site);
    // systemd gives no answer: nobody says that it runs
    bed.server.fails.borrow_mut().insert("systemctl show");
    assert_eq!(back(), site);
    bed.server.fails.borrow_mut().clear();
    assert_eq!(back(), Done::Back { stays_away: BTreeSet::new() });
    assert!(!bed.has(&list));
}

/// Anna's account was ended and deleted, and Clara's got its number. Each has a list of its own, and none of the files of the other.
#[test]
fn an_account_with_the_number_of_an_older_one_has_its_own_list() {
    let bed = Bed::new("accounts-stopped-number");
    bed.place().make_folder(Path::new("/var/lib/azlin-root/ended"), 0o700).unwrap();
    let (annas, annas_job) = (claras_list("anna"), claras_list("anna").replace(".json", "-0"));
    let text = format!(r#"{{"login":"anna","units":[],"lingers":"no","files":[{{"was":"/var/spool/cron/crontabs/anna","is":"{annas_job}"}}]}}"#);
    bed.owned.bed.put(&annas, &text);
    bed.owned.bed.put(&annas_job, "annas\n");
    bed.claras("/var/spool/cron/crontabs/clara", "hers\n");
    let job = Runs::Job("/var/spool/cron/crontabs/clara".into());
    assert_eq!(bed.done(Order::End { account: login("clara") }), Done::Ended { stays: Seen::Known(BTreeSet::new()), stopped: Seen::Known(BTreeSet::from([job])) });
    assert_eq!(bed.done(Order::BringBack { account: login("clara") }), Done::Back { stays_away: BTreeSet::new() });
    assert_eq!(bed.text("/var/spool/cron/crontabs/clara"), "hers\n");
    assert_eq!((bed.text(&annas), bed.text(&annas_job)), (text, "annas\n".to_string()));
}
