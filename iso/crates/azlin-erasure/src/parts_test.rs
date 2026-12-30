//! That each table has its decision.

use super::*;

const SPACE: SpaceId = SpaceId::from_bytes([1; 16]);

/// All parts in the order in which they go.
fn all_parts() -> Vec<Part> {
    let once = core::iter::successors(Some(OncePart::FIRST), |part| part.next());
    let space = core::iter::successors(Some(SpacePart::FIRST), |part| part.next());
    let last = core::iter::successors(Some(LastPart::FIRST), |part| part.next());
    once.map(Part::Once)
        .chain(space.map(|part| Part::OfSpace(SPACE, part)))
        .chain(last.map(Part::Last))
        .collect()
}

#[test]
fn each_table_belongs_to_a_part() {
    let parts = all_parts();
    assert_eq!(parts.len(), 12);
    for table in Table::ALL {
        let goes = parts.iter().any(|part| part.tables().contains(&table));
        let by_itself = table.leaves() == Leaves::UntilItsDay;
        assert_ne!(goes, by_itself, "who takes rows out of {}", table.name());
    }
}

#[test]
fn no_table_stands_twice() {
    let mut names: Vec<&str> = Table::ALL.iter().map(|table| table.name()).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), Table::ALL.len());
}

#[test]
fn only_the_team_log_the_numbers_and_a_used_invitation_stay() {
    let stays: Vec<(Table, Leaves)> = Table::ALL
        .iter()
        .map(|table| (*table, table.leaves()))
        .filter(|(_, leaves)| *leaves != Leaves::NoRow)
        .collect();
    let expected = [
        (Table::LogEntry, Leaves::TeamLog),
        (Table::LogMark, Leaves::TeamLog),
        (Table::SpaceRow, Leaves::NumbersOfSpaces),
        (Table::ShareRow, Leaves::NumbersOfLinks),
        (Table::Invitation, Leaves::UntilItsDay),
        (Table::SyncRow, Leaves::TeamLog),
    ];
    assert_eq!(stays, expected);
}

#[test]
fn keys_go_before_what_they_open() {
    assert_eq!(OncePart::FIRST, OncePart::NamesKeys);
    assert_eq!(SpacePart::FIRST, SpacePart::Keys);
    assert_eq!(all_parts().last(), Some(&Part::Last(LastPart::Account)));
}
