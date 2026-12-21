//! Formulas that follow their cells.

use crate::{
    model::{axis, Grid, CELLS, NAME, SHEETS},
    op::Owner,
    sim::person,
    Edit, Id, Node, Replica, Value,
};

fn sheet(name: &str, cells: &[(u64, u64, &str)]) -> Node {
    let cells = cells.iter().map(|(r, c, v)| ((*r, *c), Node::default().with("v", Value::text(v)))).collect();
    Node::default().with(NAME, Value::text(name)).with_grid(CELLS, Grid { rows: None, cols: None, cells })
}

fn book(sheets: Vec<Node>) -> Replica {
    let mut r = Replica::new(person(0), 1);
    r.edit(1, false, |e| e.become_node(Owner::Root, &Node::default().with_list(SHEETS, sheets))).expect("a book");
    r
}

fn cell(r: &Replica, sheet: usize, at: (u64, u64)) -> String {
    let node = r.read();
    let cells = &node.lists[SHEETS][sheet].node.grids[CELLS].cells;
    cells.get(&at).and_then(|n| n.fields["v"].as_text().map(str::to_string)).unwrap_or_default()
}

fn id(r: &Replica, sheet: usize) -> Id {
    r.read().lists[SHEETS][sheet].id.expect("an id")
}

fn change(r: &mut Replica, f: impl FnOnce(&mut Edit<'_>) -> Result<(), crate::Refused>) {
    r.edit(9, false, f).expect("changes");
}

#[test]
fn references_follow_rows_and_columns() {
    let formulas = [
        "=A1+B2",
        "=SUM($A$1:B3)*2",
        "=IF(A3=\"A1 stays\",LOG10(A3),Rate.2024+A1B)",
        "=Second!B2+'My Sheet'!$A3+A3",
        "=SUM(A:B)+SUM(2:3)",
        "=Nowhere!A3+A3",
        "=a1",
    ];
    let cells: Vec<(u64, u64, &str)> = formulas.iter().enumerate().map(|(k, f)| (10 + k as u64, 0, *f)).collect();
    let mut r = book(vec![sheet("First", &cells), sheet("Second", &[]), sheet("My Sheet", &[])]);
    for (k, f) in formulas.iter().enumerate() {
        let shown = if *f == "=a1" { "=A1" } else { f };
        assert_eq!(cell(&r, 0, (10 + k as u64, 0)), shown);
    }
    let (first, my) = (id(&r, 0), id(&r, 2));
    change(&mut r, |e| {
        e.items(&axis(Owner::Item(first), CELLS, true), 1, 1)?;
        e.items(&axis(Owner::Item(first), CELLS, false), 0, 2)?;
        e.items(&axis(Owner::Item(my), CELLS, true), 0, 5)?;
        e.set(Owner::Item(my), NAME, Value::text("Budget"))
    });
    let shown: Vec<String> = (0..formulas.len() as u64).map(|k| cell(&r, 0, (11 + k, 2))).collect();
    assert_eq!(
        shown,
        [
            "=C1+D3",
            "=SUM($C$1:D4)*2",
            "=IF(C4=\"A1 stays\",LOG10(C4),Rate.2024+A1B)",
            "=Second!B2+Budget!$A8+C4",
            "=SUM(C:D)+SUM(3:4)",
            "=Nowhere!A3+C4",
            "=C1",
        ]
    );
}

#[test]
fn a_range_shrinks_and_a_lost_cell_says_so() {
    let mut r = book(vec![sheet("S", &[(9, 0, "=SUM(A2:A5)"), (9, 1, "=A3*$B$4"), (9, 2, "=SUM(B4:B4)"), (9, 3, "=SUM(5:6)")])]);
    let s = id(&r, 0);
    let rows = axis(Owner::Item(s), CELLS, true);
    change(&mut r, |e| e.delete(&rows, 4, 1));
    assert_eq!(cell(&r, 0, (8, 0)), "=SUM(A2:A4)");
    assert_eq!(cell(&r, 0, (8, 3)), "=SUM(5:5)");
    change(&mut r, |e| e.delete(&rows, 1, 1));
    assert_eq!(cell(&r, 0, (7, 0)), "=SUM(A2:A3)");
    assert_eq!(cell(&r, 0, (7, 1)), "=A2*$B$3");
    change(&mut r, |e| e.delete(&rows, 1, 2));
    assert_eq!(cell(&r, 0, (5, 0)), "=SUM(#REF!:#REF!)", "nothing is left of it");
    assert_eq!(cell(&r, 0, (5, 1)), "=#REF!*#REF!");
    assert!(r.undo(10));
    assert_eq!(cell(&r, 0, (7, 0)), "=SUM(A2:A3)");
}

#[test]
fn a_formula_typed_while_somebody_inserts_a_row_means_the_same_cell() {
    let r = book(vec![sheet("S", &[(4, 0, "5"), (6, 0, "=A5")])]);
    let start = r.settle_alone().expect("settles");
    let members = crate::sim::members(2);
    let mut one = Replica::open(person(0), 2, Some(&start), None, &members).expect("opens");
    let mut two = Replica::open(person(1), 3, Some(&start), None, &members).expect("opens");
    let s = id(&one, 0);
    change(&mut one, |e| e.items(&axis(Owner::Item(s), CELLS, true), 0, 1).map(|_| ()));
    let target = {
        let mut node = two.read();
        let grid = node.lists.get_mut(SHEETS).expect("sheets")[0].node.grids.get_mut(CELLS).expect("cells");
        grid.cells.insert((6, 1), Node::default().with("v", Value::text("=A5*2")));
        node
    };
    change(&mut two, |e| e.become_node(Owner::Root, &target));
    two.steps_from(0).into_iter().for_each(|c| {
        one.hear(c, crate::Role::Edit);
    });
    assert_eq!(cell(&one, 0, (7, 1)), "=A6*2");
    assert_eq!(cell(&one, 0, (7, 0)), "=A6");
    assert!(one.conflicts().is_empty());
}

#[test]
fn columns_have_names() {
    for (index, name) in [(0, "A"), (25, "Z"), (26, "AA"), (701, "ZZ"), (702, "AAA"), (16_383, "XFD")] {
        assert_eq!(super::column_name(index), name);
        assert_eq!(super::column_index(name), Some(index));
    }
    assert_eq!(super::column_index("XFE"), None);
}
