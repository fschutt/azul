use azlin_syscalls::reach::Files;

use super::*;

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(ToString::to_string).collect()
}

/// init checked both already. This process opens what stands on its command line, so it looks again.
#[test]
fn it_takes_a_whole_disk_and_the_label_of_a_data_disk() {
    let (disk, label) = named(&words(&["sdb", "azlin-data3"])).unwrap();
    assert_eq!((disk.as_str(), label.as_str()), ("sdb", "azlin-data3"));
    for wrong in [
        &["sdb"][..],
        &["sdb1", "azlin-data3"],
        &["../sdb", "azlin-data3"],
        &["-f", "azlin-data3"],
        &["sdb", "azlin-meta"],
        &["sdb", "-f"],
        &["sdb", "azlin-data3", "-f"],
    ] {
        assert!(named(&words(wrong)).is_err(), "{wrong:?}");
    }
}

/// What it may change is one disk, and what it may start is one program.
#[test]
fn it_writes_to_its_disk_and_to_nothing_else() {
    let reach = one_disk(Path::new(MKFS), Path::new("/dev/sdb"));
    let with = |may: Files| -> Vec<&str> {
        reach
            .places
            .iter()
            .filter(|place| place.may == may)
            .filter_map(|place| place.path.to_str())
            .collect()
    };
    assert_eq!(with(Files::Device), ["/dev/sdb"]);
    assert_eq!(with(Files::Run), [MKFS]);
    assert_eq!(with(Files::Write), [""; 0]);
    assert!(with(Files::Read)
        .iter()
        .all(|path| !["/", "/dev", "/run", "/etc", "/data"].contains(path)));
    assert_eq!(reach.tcp.connects, Connects::To(vec![]));
    assert_eq!(reach.udp.sends, Sends::To(vec![]));
    assert!(reach.tcp.listens.is_empty() && reach.udp.listens.is_empty());
}
