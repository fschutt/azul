use super::{Room, Write, KEPT_FREE};

const PLAN: u64 = 100 * 1024 * 1024;

#[test]
fn new_files_leave_room_for_the_entry_of_a_cleaning() {
    let pack = u64::from(KEPT_FREE.get());
    let line = PLAN - pack;
    for write in [Write::NewFile, Write::CleaningPack] {
        assert_eq!(write.room(line - 1000, 1000, PLAN), Room::Enough);
        assert_eq!(write.room(line - 1000, 1001, PLAN), Room::Full);
    }
    for write in [Write::RemovedFile, Write::CleaningEntry] {
        assert_eq!(write.room(line, pack, PLAN), Room::Enough);
        assert_eq!(write.room(line, pack + 1, PLAN), Room::Full);
    }
}

/// The person has gone to a smaller plan, and more is stored than it allows.
#[test]
fn an_account_beyond_its_plan_takes_no_file() {
    for write in [Write::NewFile, Write::CleaningEntry] {
        assert_eq!(write.room(2 * PLAN, 1, PLAN), Room::Full);
        assert_eq!(write.room(u64::MAX, u64::MAX, PLAN), Room::Full);
    }
}
