//! Gate: a text is edited in one place (the owner, 22 December 2026).
//!
//! The editor of the engine (`RichTextEditor`) knows the caret, the selection, the focus and what was typed; the kit
//! (`azul_appkit::text_ribbon`, `azul_appkit::flow`) knows the tools of a text: their buttons, words, keys and what each of them does. A program
//! under apps/ says which tools its text allows, and nothing else. Every fault that was mended four times stood in a copy of one of the two:
//!
//! - `engine-edit-call`: the engine's edit functions of `CallbackInfo` (what was typed and not taken yet, the document of an edit, a format at
//!   the caret, letting go of a text). A program that calls one edits text beside the editor.
//! - `own-text-tool`: a command of the editor that is a tool of the kit (`RichTextCommand::ToggleFormat`, `ToggleKind`, `Paste`, `Undo` ..). The
//!   kit's is `Quick::Bold`, run by `flow::press`.
//!
//! What the editor has and the kit has no tool for (a table, a page break, a font, a link) is a program's own. The counts are exact and only go
//! down. Comments and test items are not read. The scenes that hold the behaviour are scripts/ci/editing/scenes.txt.

use azul_srcgate::{method_calls, Allow, Budget, Gate, Located, Orphans, Root, Rule};

const ROOTS: &[Root] = &[Root { dir: "apps", min_files: 150 }];

const EDIT: &str = "engine-edit-call";
const TOOL: &str = "own-text-tool";

const EDIT_CALLS: &[&str] = &[
    "get_unsynced_text_edits",
    "get_document_edit_clone",
    "mark_document_edit_applied",
    "mark_text_revision_synced",
    "toggle_text_format",
    "reset_editor_content",
    "delete_backward",
];

const TOOLS: &[&str] = &[
    "ToggleFormat", "ToggleKind", "ToggleQuote", "SetAlign", "Indent", "Outdent", "InsertRule", "Cut", "Copy", "Paste", "Undo", "Redo", "SetFontColor", "SetHighlight",
];

fn edits(t: &[Located]) -> Vec<usize> {
    let mut lines: Vec<usize> = EDIT_CALLS.iter().flat_map(|name| method_calls(t, name)).collect();
    lines.sort_unstable();
    lines
}

fn tools(t: &[Located]) -> Vec<usize> {
    t.windows(4)
        .filter(|w| w[0].tok.is_ident("RichTextCommand") && w[1].tok.is_punct(':') && w[2].tok.is_punct(':') && TOOLS.iter().any(|name| w[3].tok.is_ident(name)))
        .map(|w| w[3].line)
        .collect()
}

const ALLOWED: &[Allow] = &[
    Allow::exactly("apps/mail/src/ui_compose.rs", EDIT, 1, "a message window starts with a text of its own; goes when the editor's state names its document"),
    Allow::exactly("apps/notes/src/jobs.rs", EDIT, 2, "another page is shown, or its file changed on the disk; goes when the editor's state names its document"),
    Allow::exactly("apps/notes/src/ui.rs", EDIT, 1, "no page is open any more; goes when the editor's state names its document"),
    Allow::exactly("apps/notes/src/ui_history.rs", EDIT, 1, "an older version takes the place of the page; goes when the editor's state names its document"),
    Allow::exactly("apps/show/src/flow_ui.rs", EDIT, 3, "another presentation is shown, or a command changed the deck: goes when the editor's state names its document; and /delete takes the selected text away"),
    Allow::exactly("apps/show/src/views.rs", EDIT, 2, "a cell of a table on a slide is a contenteditable of AzShow's own; goes with a shared text field for cells"),
    Allow::exactly("apps/mail/src/ui_main.rs", EDIT, 1, "the search line is a contenteditable of AzMail's own; goes with the kit's text field"),
    Allow::exactly("apps/maps/src/lib.rs", EDIT, 1, "the search line is a contenteditable of AzMaps' own; goes with the kit's text field"),
    Allow::exactly("apps/tasks/src/chrome.rs", EDIT, 1, "a line of AzTasks is a contenteditable of its own; goes with the kit's text field"),
    Allow::exactly("apps/tasks/src/detail.rs", EDIT, 1, "a line of AzTasks is a contenteditable of its own; goes with the kit's text field"),
    Allow::exactly("apps/tasks/src/jobs.rs", EDIT, 1, "a line of AzTasks is a contenteditable of its own; goes with the kit's text field"),
    Allow::exactly("apps/tasks/src/list.rs", EDIT, 2, "a line of AzTasks is a contenteditable of its own; goes with the kit's text field"),
    Allow::exactly("apps/widgets/src/forms.rs", EDIT, 1, "the showcase of the toolkit: Reset of a form gives every field its first text, which is what this call is for"),
    Allow::exactly("apps/writer/src/ribbon.rs", TOOL, 2, "a named style of AzWriter sets the kind of the line and the quote together"),
];

#[test]
fn a_program_edits_its_text_through_the_editor_and_the_kits_tools_only() {
    Gate {
        name: "text_edit",
        roots: ROOTS,
        rules: vec![
            Rule::new(
                EDIT,
                edits,
                &["info.reset_editor_content(host, false);", "let edits = info.get_unsynced_text_edits();", "info.toggle_text_format(host, format);"],
                &["editor.sync(*info);", "flow::press(&mut editor, info, Quick::Bold);", "reset_editor_content;"],
            ),
            Rule::new(
                TOOL,
                tools,
                &[
                    "let c = RichTextCommand::ToggleFormat(RichFormat::Bold);",
                    "let c = azul::widgets::RichTextCommand::Paste;",
                    "run(RichTextCommand::ToggleKind(RichBlockKind::Bullet(0)));",
                ],
                &["let c = RichTextCommand::InsertPageBreak;", "let c = RichTextCommand::SetFontSize(22);", "let c = Quick::Paste;", "let c = Command::Undo;"],
            ),
        ],
        budget: Budget(ALLOWED),
        orphans: Orphans::Fail,
    }
    .run();
}
