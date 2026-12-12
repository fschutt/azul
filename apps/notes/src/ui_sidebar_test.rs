//! The sidebar's rules: the save state's pie, which row the shown scope is, what the rail holds.

use azul::widgets::PieTone;

use super::*;

fn nb(path: &str) -> nav::NotebookRow {
    nav::NotebookRow {
        path: path.into(),
        name: path.rsplit('/').next().unwrap_or(path).into(),
        count: 1,
        depth: path.matches('/').count(),
        has_children: false,
    }
}

#[test]
fn a_saved_note_is_a_full_good_pie_one_on_the_way_is_half_busy_and_a_failure_is_full_and_red() {
    assert_eq!(save_pie(&Status::Saved), (1.0, PieTone::Good));
    assert_eq!(save_pie(&Status::Idle), (1.0, PieTone::Good));
    assert_eq!(save_pie(&Status::Editing), (0.5, PieTone::Busy));
    assert_eq!(save_pie(&Status::Saving), (0.5, PieTone::Busy));
    assert_eq!(save_pie(&Status::Error("disk full".into())), (1.0, PieTone::Danger));
}

#[test]
fn the_shown_scope_is_the_row_of_the_same_name_and_the_library_when_the_row_is_gone() {
    let notebooks = vec![nb("Home"), nb("Work"), nb("Work/Design")];
    let tags = vec![("plan".to_string(), 3), ("Ideas".to_string(), 1)];
    assert_eq!(shown_of(&Scope::All, &notebooks, &tags), Shown::All);
    assert_eq!(shown_of(&Scope::Pinned, &notebooks, &tags), Shown::Pinned);
    assert_eq!(shown_of(&Scope::Trash, &notebooks, &tags), Shown::Trash);
    assert_eq!(shown_of(&Scope::Notebook("Work/Design".into()), &notebooks, &tags), Shown::Notebook(2));
    assert_eq!(shown_of(&Scope::Tag("ideas".into()), &notebooks, &tags), Shown::Tag(1), "a tag is found in any case");
    assert_eq!(shown_of(&Scope::Notebook("Gone".into()), &notebooks, &tags), Shown::All);
    assert_eq!(shown_of(&Scope::Tag("gone".into()), &notebooks, &tags), Shown::All);
}

#[test]
fn the_formatting_buttons_of_the_rail_have_tags_below_the_flows_limit_and_bold_is_the_last() {
    for quick in &FORMAT_QUICK {
        assert!(quick.tag() < azul_appkit::flow_rules::TAG_LIMIT);
    }
    assert_eq!(FORMAT_QUICK[FORMAT_QUICK.len() - 1], Quick::Bold, "the most used is the nearest to the thumb");
    // our own tags start where the flow's end, so that no report is taken for the other's
    for own in nav::OWN_QUICK {
        assert!(nav::own_quick_tag(own) >= azul_appkit::flow_rules::TAG_LIMIT);
    }
}
