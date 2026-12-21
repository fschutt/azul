//! The selection stays on its messages while the rows move under it.

use super::*;

#[test]
fn new_mail_above_moves_the_selection_with_its_messages() {
    let rows = |uids: &[u32]| -> Vec<ListRow> {
        std::iter::once(ListRow::Group(DateGroup::Today))
            .chain(uids.iter().map(|uid| ListRow::Message(*uid)))
            .collect()
    };
    assert_eq!(rows_of(&rows(&[5, 4, 3]), &[4]), vec![2]);
    // Two new messages arrive: row 2 is another mail now, and Delete must not take that one.
    assert_eq!(rows_of(&rows(&[7, 6, 5, 4, 3]), &[4]), vec![4]);
    assert_eq!(rows_of(&rows(&[7, 5, 3]), &[4]), Vec::<u64>::new(), "gone from the list");
    assert_eq!(rows_of(&rows(&[5, 4, 3]), &[3, 5]), vec![1, 3], "ascending");
}
