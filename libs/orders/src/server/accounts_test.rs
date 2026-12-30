use azul_testroom::Room;

use super::*;
use crate::{server::kernel, testing::content};

fn place(name: &str, passwd: &str) -> (Room, Place) {
    let room = Room::new(name);
    let place = Place::below(room.path(), kernel::user());
    place.make_folder(Path::new("/etc"), 0o755).unwrap();
    place.put(Path::new(PASSWD), &content(passwd)).unwrap();
    (room, place)
}

#[test]
fn an_account_is_found_by_its_whole_name() {
    let (_room, place) = place("accounts", "root:x:0:0:root:/root:/bin/bash\nstalwart2:x:7:7::/:/bin/sh\nstalwart:x:998:997::/var/lib/stalwart:/usr/sbin/nologin\n");
    assert_eq!(account(&place, "stalwart"), Read::Known(Account { user: 998, group: 997 }));
    assert_eq!(account(&place, "root"), Read::Known(Account { user: 0, group: 0 }));
    for none in ["stal", "", "stalwart:x", "STALWART"] {
        assert_eq!(account(&place, none), Read::NotThere, "{none}");
    }
}

#[test]
fn a_line_that_does_not_say_one_number_is_not_known() {
    for bad in ["stalwart\n", "stalwart:x:998\n", "stalwart:x:-1:997:\n", "stalwart:x::997:\n", "stalwart:x:998:997:\nstalwart:x:0:0:\n"] {
        let (_room, place) = place("accounts-bad", bad);
        assert_eq!(account(&place, "stalwart"), Read::NotKnown(Why::Unreadable), "{bad}");
    }
}
