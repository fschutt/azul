use azul_crypto::rng::OsRng;
use azul_storage::testing::TempDir;

use super::*;

fn network(members: &[&str]) -> Network {
    let mut network = Network::new("main").unwrap();
    for member in members {
        network.add(member).unwrap();
    }
    network
}

#[test]
fn a_network_is_text_that_reads_back_the_same_and_its_members_are_sorted() {
    let mut made = network(&["two", "one"]);
    made.epoch = 3;
    let text = made.to_text();
    assert_eq!(text, "azproxy-network 1\nepoch 3\nmember one\nmember two\n");
    assert_eq!(read_network("main", &text).unwrap(), made);
    assert_eq!(read_network("main", "azproxy-network 1\nepoch 0\n").unwrap().members.len(), 0, "a network may have no member yet");
}

#[test]
fn a_member_is_added_once_and_taken_out_with_a_new_epoch() {
    let mut made = network(&["one"]);
    assert!(!made.add("one").unwrap(), "the same proxy twice is no change");
    assert_eq!((made.members.clone(), made.epoch), (vec!["one".to_string()], 0));
    assert!(made.add("two").unwrap());
    assert_eq!(made.epoch, 0, "a member that joins changes no key");
    assert!(made.remove("one").unwrap());
    assert_eq!((made.members.clone(), made.epoch), (vec!["two".to_string()], 1), "a member that goes raises the epoch");
    assert!(!made.remove("one").unwrap(), "a proxy that is no member goes nowhere");
    assert_eq!(made.epoch, 1);
    made.epoch = u32::MAX;
    assert_eq!(made.remove("two").unwrap_err().code, "sdt-network-epoch");
    assert_eq!(made.members, ["two"], "nothing changes when the epoch cannot go higher");
}

#[test]
fn a_name_that_is_none_is_refused_for_a_network_and_for_a_member() {
    for bad in ["", ".x", "-x", "a b", "a/b"] {
        assert_eq!(Network::new(bad).unwrap_err().code, "sdt-name", "{bad:?}");
        assert_eq!(network(&[]).add(bad).unwrap_err().code, "sdt-name", "{bad:?}");
    }
}

#[test]
fn the_most_members_is_one_less_than_the_slots_of_a_file_and_the_sentence_says_so() {
    let mut made = Network::new("big").unwrap();
    for index in 0..MAX_MEMBERS {
        assert!(made.add(&format!("proxy-{index:02}")).unwrap());
    }
    assert_eq!(made.members.len(), 15);
    let error = made.add("one-too-many").unwrap_err();
    assert_eq!(error.code, "sdt-network-full");
    assert!(error.detail.contains("15") && error.detail.contains("16 key slots"), "{}", error.detail);
    assert!(error.detail.contains("second network"), "a fleet over the most is told what to do: {}", error.detail);
    assert_eq!(made.members.len(), 15);
    assert!(!made.add("proxy-00").unwrap(), "a member that is there is no change, even when the network is full");
}

#[test]
fn a_file_that_is_not_exactly_the_shape_is_refused_with_a_sentence() {
    for (text, wanted) in [
        ("azproxy-network 2\nepoch 0\n", "another version"),
        ("hello\nepoch 0\n", "not a file of this kind"),
        ("azproxy-network 1\nmember one\n", "epoch"),
        ("azproxy-network 1\nepoch x\n", "bad epoch"),
        ("azproxy-network 1\nepoch 0\nmember two\nmember one\n", "sorted"),
        ("azproxy-network 1\nepoch 0\nmember one\nmember one\n", "sorted"),
        ("azproxy-network 1\nepoch 0\nmember a b\n", "bad member"),
        ("azproxy-network 1\nepoch 0\nmember one\nextra x\n", "does not know"),
    ] {
        let error = read_network("main", text).unwrap_err();
        assert_eq!(error.code, "sdt-record", "{text:?}");
        assert!(error.detail.contains(wanted), "{text:?}: {}", error.detail);
    }
    let sixteen: String = (0..16).map(|index| format!("member p{index:02}\n")).collect();
    let error = read_network("main", &format!("azproxy-network 1\nepoch 0\n{sixteen}")).unwrap_err();
    assert!(error.detail.contains("more than 15"), "{}", error.detail);
}

#[test]
fn a_network_is_listed_and_loaded_by_name_and_a_name_that_is_none_says_what_to_run() {
    let dir = TempDir::new("sdt-network");
    let home = dir.path();
    fs::create_dir_all(home.join("networks")).unwrap();
    fs::write(home.join("networks/main"), network(&["one", "two"]).to_text()).unwrap();
    fs::write(home.join("networks/.hidden"), "x").unwrap();
    fs::write(home.join("networks/other"), "azproxy-network 1\nepoch 0\n").unwrap();
    assert_eq!(networks(home), ["main", "other"]);
    assert_eq!(load_network(home, "main").unwrap().members, ["one", "two"]);
    assert!(load_network(home, "other").unwrap().members.is_empty());
    for bad in ["nope", "../main", "", ".hidden"] {
        assert_eq!(load_network(home, bad).unwrap_err().code, "sdt-no-network", "{bad:?}");
    }
    assert!(load_network(home, "nope").unwrap_err().detail.contains("azproxy network create nope"));
    fs::write(home.join("networks/broken"), "azproxy-network 1\nepoch\n").unwrap();
    assert_eq!(load_network(home, "broken").unwrap_err().code, "sdt-record");
}

#[test]
fn a_site_of_a_network_has_one_id_in_every_version_and_an_id_of_its_own() {
    let dir = TempDir::new("sdt-network-site");
    let home = dir.path();
    let first = network_site_id(home, "main", "a.test", &mut OsRng).unwrap();
    assert_eq!(network_site_id(home, "main", "a.test", &mut OsRng).unwrap(), first, "the id is kept");
    let other_site = network_site_id(home, "main", "b.test", &mut OsRng).unwrap();
    let other_network = network_site_id(home, "second", "a.test", &mut OsRng).unwrap();
    assert!(first != other_site && first != other_network && other_site != other_network);
    assert!(home.join("network-sites/main@a.test").is_file());
    for (network, site) in [("main", "A.test"), ("main", "a b"), ("../x", "a.test"), ("main", ""), ("main", "../x")] {
        let error = network_site_id(home, network, site, &mut OsRng).unwrap_err();
        assert!(error.code == "sdt-name" || error.code == "sdt-site-name", "{network:?} {site:?}: {}", error.code);
    }
}

/// The id is written to a part file first, and that has a longer name than the file. A name that fits only without it would give an error of the disk.
#[test]
fn the_longest_name_of_a_site_still_has_room_for_its_part_file() {
    let dir = TempDir::new("sdt-network-long");
    // Four labels of 50 characters with their dots are 204, and `.test` is 5.
    let host = |bytes: usize| format!("{}{}.test", format!("{}.", "a".repeat(50)).repeat(4), "b".repeat(bytes - 209));
    let (fits, does_not) = (host(226), host(227));
    assert_eq!((fits.len(), does_not.len()), (226, 227));
    network_site_id(dir.path(), "main", &fits, &mut OsRng).unwrap();
    assert_eq!(network_site_id(dir.path(), "main", &does_not, &mut OsRng).unwrap_err().code, "sdt-site-name");
    let refused = network_site_id(dir.path(), &"n".repeat(250), "a.test", &mut OsRng).unwrap_err();
    assert!(refused.code == "sdt-site-name" && refused.detail.contains("not more than 0 characters"), "{refused:?}");
}
