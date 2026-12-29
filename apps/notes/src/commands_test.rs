//! The table of the bar's commands and what its words run.

use azul_appkit::command_bar_rules;

use super::*;
use crate::model::Note;

fn note(id: &str, notebook: &str, title: &str) -> Note {
    let mut n = Note::new(id, notebook, 1_000);
    n.meta.title = title.to_string();
    n.dirty = false;
    n.refresh();
    n
}

fn library() -> Library {
    let mut lib = Library::default();
    lib.notes.push(note("a", "Work/Design", "Release notes"));
    lib.notes.push(note("b", "Work/Design", "Ideas"));
    lib.notes.push(note("c", "Personal/Recipes", "Pancakes"));
    lib.notes.push(note("d", ".trash/Work", "Old release plan"));
    lib.notebooks.insert("Archive".to_string());
    lib
}

#[test]
fn the_table_has_no_problem_the_kit_can_name() {
    assert_eq!(command_bar_rules::check(&COMMANDS), Vec::<String>::new());
}

#[test]
fn every_command_of_the_table_runs_something() {
    let lib = library();
    let shown = Scope::Notebook("Work/Design".to_string());
    for command in &COMMANDS {
        // words every argument of the table understands
        let words = match command.name {
            "open" => "ideas",
            "show" => "all",
            "move" => "Archive",
            _ => "",
        };
        assert!(
            action_of(command.action, words, &lib, &shown).is_ok(),
            "{} ({}) runs nothing",
            command.name,
            command.action
        );
    }
}

/// Whether `key` has words in English, in AzNotes's own list or in one of the kits it uses (the Share sheet has its own).
fn has_words(key: &str) -> bool {
    let starts = |words: &str| words.lines().any(|line| line.split_once('=').is_some_and(|(name, _)| name.trim_end() == key));
    crate::l10n::sources().iter().any(|(language, words)| language == "en" && starts(words))
}

#[test]
fn every_command_has_an_icon_a_title_and_one_action() {
    let mut seen: Vec<usize> = Vec::new();
    for command in &COMMANDS {
        assert!(!command.icon.is_empty(), "{} has no icon", command.name);
        let of_the_kit = Quick::of_command(command.action).is_some_and(|tool| tool.key() == command.title);
        assert!(has_words(command.title) || of_the_kit, "{} has no title", command.name);
        assert!(!seen.contains(&command.action), "{} repeats an action", command.name);
        seen.push(command.action);
    }
}

#[test]
fn a_notebook_is_found_by_its_path_or_its_name_in_any_case() {
    let lib = library();
    assert_eq!(find_notebook(&lib, "work/design").as_deref(), Some("Work/Design"));
    assert_eq!(find_notebook(&lib, " Recipes ").as_deref(), Some("Personal/Recipes"));
    assert_eq!(find_notebook(&lib, "Work").as_deref(), Some("Work"), "a parent notebook exists too");
    assert_eq!(find_notebook(&lib, "archive").as_deref(), Some("Archive"), "a notebook with no page");
    assert_eq!(find_notebook(&lib, "nothing"), None);
    assert_eq!(find_notebook(&lib, ""), None);
}

#[test]
fn a_page_is_found_by_the_start_of_its_title_before_the_middle_and_never_in_the_trash() {
    let lib = library();
    assert_eq!(find_page(&lib, "ideas").as_deref(), Some("b"));
    assert_eq!(find_page(&lib, "pan").as_deref(), Some("c"));
    assert_eq!(find_page(&lib, "notes").as_deref(), Some("a"), "the middle of a title");
    assert_eq!(find_page(&lib, "release").as_deref(), Some("a"), "the trashed page of that name is left out");
    assert_eq!(find_page(&lib, "plan"), None, "only the trashed page holds it");
    assert_eq!(find_page(&lib, ""), None);
}

#[test]
fn a_section_is_all_pinned_trash_a_tag_or_a_notebook() {
    let mut lib = library();
    lib.notes[0].meta.tags = vec!["planning".to_string()];
    assert_eq!(find_section(&lib, "ALL"), Some(Scope::All));
    assert_eq!(find_section(&lib, "pinned"), Some(Scope::Pinned));
    assert_eq!(find_section(&lib, "trash"), Some(Scope::Trash));
    assert_eq!(find_section(&lib, "#Planning"), Some(Scope::Tag("planning".to_string())));
    assert_eq!(find_section(&lib, "#nothing"), None);
    assert_eq!(find_section(&lib, "recipes"), Some(Scope::Notebook("Personal/Recipes".to_string())));
    assert_eq!(find_section(&lib, "nothing"), None);
}

#[test]
fn the_words_after_a_name_say_which_notebook_page_or_section() {
    let lib = library();
    let shown = Scope::All;
    assert_eq!(action_of(id::MOVE, "archive", &lib, &shown), Ok(Action::MoveTo("Archive".to_string())));
    assert_eq!(action_of(id::MOVE, "nowhere", &lib, &shown), Err("aznotes-cmd-no-notebook"));
    assert_eq!(action_of(id::OPEN, "pancakes", &lib, &shown), Ok(Action::Open("c".to_string())));
    assert_eq!(action_of(id::OPEN, "zzz", &lib, &shown), Err("aznotes-cmd-no-page"));
    assert_eq!(action_of(id::SHOW, "pinned", &lib, &shown), Ok(Action::ShowScope(Scope::Pinned)));
    assert_eq!(action_of(id::SHOW, "zzz", &lib, &shown), Err("aznotes-cmd-no-section"));
    assert_eq!(action_of(Quick::Heading2.command().action, "", &lib, &shown), Ok(Action::Tool(Quick::Heading2)));
    assert_eq!(action_of(id::SORT, "title", &lib, &shown), Ok(Action::Sort(SortKey::Title)));
    assert_eq!(action_of(id::SORT, "size", &lib, &shown), Err("aznotes-cmd-sort-key"));
    assert_eq!(action_of(id::THEME, "flat", &lib, &shown), Ok(Action::SetTheme("flat")));
    assert_eq!(action_of(id::MODE, "dark", &lib, &shown), Ok(Action::SetMode("dark")));
    assert_eq!(action_of(id::MODE, "dim", &lib, &shown), Err("aznotes-cmd-mode-name"));
    assert_eq!(action_of(999, "", &lib, &shown), Err("aznotes-cmd-unknown"));
}

#[test]
fn renaming_and_trashing_a_notebook_act_on_the_notebook_that_is_shown() {
    let lib = library();
    let work = Scope::Notebook("Work/Design".to_string());
    assert_eq!(action_of(id::RENAME_NOTEBOOK, "", &lib, &work), Ok(Action::RenameNotebook("Work/Design".to_string())));
    assert_eq!(action_of(id::TRASH_NOTEBOOK, "", &lib, &work), Ok(Action::TrashNotebook("Work/Design".to_string())));
    assert_eq!(action_of(id::RENAME_NOTEBOOK, "", &lib, &Scope::All), Err("aznotes-cmd-needs-notebook"));
    assert!(needs_notebook(id::RENAME_NOTEBOOK) && needs_notebook(id::TRASH_NOTEBOOK) && !needs_notebook(id::PIN));
}

#[test]
fn the_commands_that_need_a_page_or_a_page_in_the_trash_are_named() {
    for name in ["pin", "history", "trash", "export pdf", "bold", "heading 1", "undo", "link"] {
        let command = COMMANDS.iter().find(|c| c.name == name).expect("a command");
        assert!(needs_page(command.action), "{name}");
    }
    for name in ["new page", "open", "show", "settings", "import", "sort", "share"] {
        let command = COMMANDS.iter().find(|c| c.name == name).expect("a command");
        assert!(!needs_page(command.action), "{name}");
    }
    assert!(needs_trashed_page(id::RESTORE) && needs_trashed_page(id::DELETE_FOREVER) && !needs_trashed_page(id::TRASH));
}
