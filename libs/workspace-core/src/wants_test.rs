use super::*;
use crate::admin_model::Workspace;

#[test]
fn a_new_workspace_asks_and_one_answer_ends_the_question() {
    assert!(Workspace::default().wants.is_open());
    assert!(Want::ALL.iter().all(|want| !Wants::of(&[*want]).is_open()));
}

#[test]
fn the_answers_are_in_the_saved_file_and_an_open_question_is_not() {
    for wants in [Wants::of(&[Want::Office]), Wants::of(&[Want::Website, Want::Office]), Wants::of(&Want::ALL)] {
        let workspace = Workspace { wants: wants.clone(), ..Workspace::default() };
        let text = serde_json::to_string(&workspace).unwrap_or_default();
        assert!(text.contains("\"wants\""), "{}", wants.names());
        let back: Workspace = serde_json::from_str(&text).unwrap_or_default();
        assert_eq!(back.wants, wants);
    }
    let text = serde_json::to_string(&Workspace::default()).unwrap_or_default();
    assert!(!text.contains("\"wants\""));
}

/// An answer is no work: a computer that has only it can still take a workspace over.
#[test]
fn a_workspace_with_only_an_answer_has_nothing_in_it() {
    let workspace = Workspace { wants: Wants::of(&[Want::Office]), ..Workspace::default() };
    assert!(workspace.is_empty() && workspace.has_nothing());
}

#[test]
fn a_press_ticks_and_the_next_one_takes_it_back() {
    let both = Wants::default().toggled(Want::Website).toggled(Want::Office);
    assert_eq!(both.names(), "office website", "the order of the question");
    assert!(both.has(Want::Office) && both.has(Want::Website) && !both.has(Want::Software));
    assert!(both.toggled(Want::Office).toggled(Want::Website).is_open());
}

#[test]
fn a_shop_and_a_team_get_the_plain_pages() {
    for plain in [Wants::default(), Wants::of(&[Want::Office]), Wants::of(&[Want::Team]), Wants::of(&[Want::Website]), Wants::of(&[Want::Office, Want::Website])] {
        assert_eq!(plain.depth(), Depth::Plain, "{}", plain.names());
    }
    for full in [Want::Software, Want::Companies, Want::Everything] {
        assert_eq!(Wants::of(&[Want::Office, full]).depth(), Depth::Full, "{}", full.name());
    }
}

/// "Show everything" is a wish of its own and none of the answers.
#[test]
fn every_answer_can_be_ticked_and_show_everything_stands_beside_them() {
    assert!(Want::ANSWERS.iter().all(|want| *want != Want::Everything && Want::ALL.contains(want)));
    assert_eq!(Want::ALL.len(), Want::ANSWERS.len() + 1);
}
