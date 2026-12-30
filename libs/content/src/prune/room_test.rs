use super::{Room, Takes, Write, KEPT_FREE};

const PLAN: u64 = 100 * 1024 * 1024;
const BEYOND: u64 = 1024 * 1024;

fn with(used: u64) -> Takes {
    Takes::Plan {
        used,
        most: PLAN,
        beyond: BEYOND,
    }
}

#[test]
fn new_files_leave_room_for_a_cleaning() {
    let ends = [
        (Write::NewFile, PLAN - u64::from(KEPT_FREE.get())),
        (Write::CleaningPack, PLAN),
        (Write::RemovedFile, PLAN + BEYOND),
        (Write::CleaningEntry, PLAN + BEYOND),
    ];
    for (write, end) in ends {
        let takes = with(end - 1000);
        assert_eq!(takes.free(write), 1000);
        assert_eq!(takes.room(write, 1000), Room::Enough);
        assert_eq!(takes.room(write, 1001), Room::Full);
        assert_eq!(Takes::Everything.room(write, u64::MAX), Room::Enough);
    }
}

/// The person has gone to a smaller plan, and more is stored than it allows.
#[test]
fn an_account_beyond_its_plan_takes_no_file() {
    for write in [Write::NewFile, Write::CleaningPack, Write::CleaningEntry] {
        assert_eq!(with(2 * PLAN).room(write, 1), Room::Full);
        assert_eq!(with(u64::MAX).room(write, u64::MAX), Room::Full);
    }
}
