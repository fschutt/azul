use super::*;

fn process(name: &str, parent: u32, began: u64) -> Above {
    Above { name: name.to_string(), parent, began }
}

#[test]
fn the_numbers_of_a_process_stand_behind_the_last_bracket() {
    let stat = "4711 (a) S 1 (b) S 700 4711 4711 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 98765 1 2 3";
    assert_eq!(above(stat), Some(process("a) S 1 (b", 700, 98765)));
    for bad in ["", "4711 (sshd", "4711 (sshd) S", "4711 (sshd) S x 1", "4711 (sshd) S 700 1 2 3"] {
        assert_eq!(above(bad), None, "{bad}");
    }
}

#[test]
fn the_connection_is_below_the_one_that_listens() {
    let began = |row: &[Above]| connection(row).map(|process| process.began);
    let listens = process("sshd", 1, 10);
    // as root
    assert_eq!(began(&[process("sh", 9, 60), process("sshd", 7, 50), listens.clone()]), Some(50));
    // newer versions have another name for the process of a connection
    assert_eq!(began(&[process("sh", 9, 60), process("sshd-session", 7, 50), listens.clone()]), Some(50));
    // as another user: the nearest one began after the sign-in, which does not say that the connection is new
    assert_eq!(began(&[process("sh", 9, 60), process("sshd-session", 8, 55), process("sshd-session", 7, 50), listens]), Some(50));
    // systemd listens
    assert_eq!(began(&[process("sh", 9, 60), process("sshd", 1, 50)]), Some(50));
    // at the console
    assert_eq!(began(&[process("sh", 9, 60), process("login", 1, 50)]), None);
}
