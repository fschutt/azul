use super::*;
use crate::{
    ids::DeviceTag,
    sheet::{Change, Person},
    stamp::Stamp,
    task::{Born, TaskCell},
};

const WEB: ProjectId = ProjectId(0xa);

fn slot() -> Slot {
    let by = Person::Member("anna".into());
    let at = |ms| Stamp { ms, count: 0, device: DeviceTag(1) };
    let mut sheet = Sheet::default();
    for ms in [1, 2] {
        sheet.add(Change { at: at(ms), set: TaskCell::Title(format!("title {ms}")), by: by.clone(), clock: None, over: None });
    }
    Slot { task: Some(Task { uid: Uid(5), born: Born { at: at(1), by }, sheet }), also: BTreeSet::from([Uid(6)]) }
}

#[test]
fn a_file_is_read_as_it_was_written() {
    let bytes = write_slot(WEB, 12, &slot());
    assert_eq!(read_slot(WEB, 12, &bytes), Read::Is(slot()));
    let vacant = Slot { task: None, also: BTreeSet::from([Uid(6)]) };
    assert_eq!(read_slot(WEB, 12, &write_slot(WEB, 12, &vacant)), Read::Is(vacant));
}

#[test]
fn a_file_that_lies_in_another_place_or_is_changed_is_left_alone() {
    let bytes = write_slot(WEB, 12, &slot());
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(matches!(read_slot(WEB, 13, &bytes), Read::Damaged(_)));
    assert!(matches!(read_slot(ProjectId(0xb), 12, &bytes), Read::Damaged(_)));
    assert!(matches!(read_slot(WEB, 12, &bytes[..bytes.len() / 2]), Read::Damaged(_)));
    assert!(matches!(read_slot(WEB, 12, b""), Read::Damaged(_)));
    let newer = text.replacen("\"version\":1", "\"version\":2", 1).replace("\"title\"", "\"something new\"");
    assert_eq!(read_slot(WEB, 12, newer.as_bytes()), Read::Newer(2));
    // The two changes of the title the other way round.
    let turned = text.replace("title 1", "title 0").replacen("\"2.0.", "\"0.0.", 1);
    assert!(matches!(read_slot(WEB, 12, turned.as_bytes()), Read::Damaged(_)));
    let twice = Slot { also: BTreeSet::from([Uid(5)]), ..slot() };
    assert!(matches!(read_slot(WEB, 12, &write_slot(WEB, 12, &twice)), Read::Damaged(_)));
}

#[test]
fn the_name_of_a_file_is_its_number() {
    assert_eq!(slot_name(WEB, 12), "tasks/000000000000000a/12.json");
    assert_eq!(number_of(WEB, &slot_name(WEB, 12)), Some(12));
    for other in ["tasks/000000000000000a/012.json", "tasks/000000000000000a/0.json", "tasks/000000000000000a/12", "tasks/000000000000000a/+1.json", "tasks/000000000000000b/12.json", "tasks/000000000000000a/1000000000.json"] {
        assert_eq!(number_of(WEB, other), None, "{other}");
    }
    assert_eq!(project_of(&project_name(WEB)), Some(WEB));
    assert_eq!(project_of("tasks/projects/x.json"), None);
}
