//! The lists of the "+", of the group icons and of the band's text and shape buttons.

use super::*;

#[test]
fn the_groups_are_the_ones_of_the_insert_tab_that_have_an_action() {
    assert_eq!(GROUPS.len(), 5);
    for group in &GROUPS {
        assert!(!group.entries().is_empty(), "{group:?} has no action");
    }
}

#[test]
fn illustrations_hold_every_shape_and_the_three_charts() {
    let entries = Group::Illustrations.entries();
    assert_eq!(entries.len(), ShapeKind::ALL.len() + 3);
    for kind in ShapeKind::ALL {
        assert!(entries.iter().any(|e| e.command == Command::Shape(kind)), "{kind:?}");
    }
    for kind in [ChartKind::Bar, ChartKind::Line, ChartKind::Pie] {
        assert!(entries.iter().any(|e| e.command == Command::Chart(kind)), "{kind:?}");
    }
}

#[test]
fn the_plus_lists_one_row_per_group_and_the_phone_lists_every_action() {
    let nodes = Overflow::Insert.nodes();
    assert_eq!(nodes.len(), GROUPS.len());
    assert_eq!(nodes[0], Node::Run(Entry::key("table_chart", "azshow-table", Command::Table)));
    assert_eq!(nodes[2], Node::Sub(Group::Illustrations));
    let all = Overflow::Insert.entries();
    let from_groups: usize = GROUPS.iter().map(|g| g.entries().len()).sum();
    assert_eq!(all.len(), from_groups);
    assert!(all.len() <= 24, "an action sheet holds 24 rows");
}

#[test]
fn the_text_list_changes_the_selected_text_with_commands_that_exist() {
    let commands: Vec<Command> = Overflow::Text.entries().into_iter().map(|e| e.command).collect();
    assert_eq!(
        commands,
        vec![
            Command::Bold,
            Command::Italic,
            Command::Underline,
            Command::Strike,
            Command::Grow(1),
            Command::Grow(-1),
            Command::Bullets
        ]
    );
}

#[test]
fn the_shape_list_has_the_nine_shapes() {
    let entries = Overflow::Shapes.entries();
    assert_eq!(entries.len(), 9);
    assert_eq!(entries[0].command, Command::Shape(ShapeKind::Rect));
    assert!(matches!(entries[0].label, Label::Shape(ShapeKind::Rect)));
}

#[test]
fn a_row_of_the_action_sheet_finds_its_entry_by_its_tag() {
    let list = Overflow::Shapes;
    assert_eq!(list.entry_of_tag(0), None, "the tag 0 is no row");
    assert_eq!(list.entry_of_tag(1).map(|e| e.command), Some(Command::Shape(ShapeKind::Rect)));
    assert_eq!(list.entry_of_tag(9).map(|e| e.command), Some(Command::Shape(ShapeKind::LineArrow)));
    assert_eq!(list.entry_of_tag(10), None);
    assert_eq!(list.entry_of_tag(usize::MAX), None);
}

#[test]
fn every_entry_has_an_icon_and_a_word_of_the_apps_resources() {
    for list in [
        Overflow::Insert,
        Overflow::Shapes,
        Overflow::Text,
        Overflow::Group(Group::Illustrations),
        Overflow::Object,
        Overflow::Drawing,
    ] {
        assert!(list.key().starts_with("azshow-"), "{list:?}");
        for entry in list.entries() {
            assert!(!entry.icon.is_empty(), "{entry:?}");
            if let Label::Key(key) = entry.label {
                assert!(key.starts_with("azshow-"), "{key}");
            }
        }
    }
}

#[test]
fn an_object_can_be_another_kind_and_a_shape_cannot() {
    let commands = |list: Overflow| list.entries().into_iter().map(|e| e.command).collect::<Vec<_>>();
    let object = commands(Overflow::Object);
    assert_eq!(object.len(), 6);
    assert_eq!(object[0], Command::ObjectKind(ObjectKind::Image));
    assert_eq!(&object[4..], &commands(Overflow::Drawing)[..]);
    assert_eq!(commands(Overflow::Drawing), [Command::ShowOnSlide, Command::Delete]);
}
