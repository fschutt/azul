use super::*;

extern "C" fn nothing(_data: RefAny, _info: CallbackInfo) -> Update {
    Update::DoNothing
}

extern "C" fn on_switch(_data: RefAny, _info: CallbackInfo, _state: azul::widgets::SegmentedState) -> Update {
    Update::DoNothing
}

extern "C" fn on_choice(_data: RefAny, _info: CallbackInfo, _index: usize) -> Update {
    Update::DoNothing
}

fn columns(count: usize) -> Vec<Column> {
    let column = |n: usize| Column {
        id: AzString::from(format!("column-{n}")),
        title: format!("Column {n}"),
        empty: AzString::from("Nothing here"),
        cards: (0..n).map(|k| card(AzString::from(format!("card-{n}-{k}")), AzString::from("card"), "a", Vec::new(), k == 0)).collect(),
        data: RefAny::new(n),
    };
    (0..count).map(column).collect()
}

fn steps(shown: usize) -> Steps {
    Steps {
        id: AzString::from("switch"),
        name: AzString::from("Columns"),
        shown,
        data: RefAny::new(0usize),
        on_switch,
        on_choice,
        on_left: nothing,
        on_right: nothing,
    }
}

fn ids(dom: &Dom, out: &mut Vec<String>) {
    if let Some(id) = dom.root.get_id().into_option() {
        out.push(id.as_str().to_owned());
    }
    for child in dom.children.as_ref() {
        ids(child, out);
    }
}

fn ids_of(dom: &Dom) -> Vec<String> {
    let mut out = Vec::new();
    ids(dom, &mut out);
    out
}

#[test]
fn a_desktop_shows_all_columns_and_a_phone_the_one_that_was_chosen() {
    let wide = ids_of(&board(AzString::from("board"), "Work", columns(3), nothing));
    assert_eq!(wide, ["board", "column-0", "column-1", "card-1-0", "column-2", "card-2-0", "card-2-1"]);
    let narrow = ids_of(&phone_board(AzString::from("board"), "Work", columns(3), steps(1)));
    assert!(narrow.contains(&"column-1".to_owned()) && !narrow.contains(&"column-2".to_owned()), "{narrow:?}");
    // A place that no column has any more is the last one.
    let gone = ids_of(&phone_board(AzString::from("board"), "Work", columns(3), steps(9)));
    assert!(gone.contains(&"column-2".to_owned()), "{gone:?}");
}

#[test]
fn a_swipe_stops_at_both_ends() {
    assert_eq!([step(0, -1, 3), step(0, 1, 3), step(2, 1, 3), step(7, -1, 3), step(0, 1, 0)], [0, 1, 2, 1, 0]);
}
