//! Gate: a "Save as" has three ends - saved, cancelled, failed - and an app hears which.
//!
//! `FileDialog::save_bytes` answers `false` for a person who closed the dialog and for a disk that is full. Eleven places told a person
//! who had cancelled that something was not saved, or said nothing when the file was not there. The apps ask through
//! `azul_appkit::share::save_as`, whose answer is a `CopyAnswer`; this gate keeps the call out of them. Comments, strings and test items
//! are not read.

use azul_srcgate::{idents, Budget, Gate, Orphans, Root, Rule};

const ROOTS: &[Root] = &[
    Root { dir: "apps", min_files: 150 },
    Root { dir: "libs", min_files: 250 },
];

fn rules() -> Vec<Rule> {
    vec![Rule::new(
        "save-bytes",
        |t| idents(t, "save_bytes"),
        &[
            "if FileDialog::save_bytes(name, mime, bytes) { said(); }",
            "let saved = azul::dialog::FileDialog::save_bytes(name, mime, bytes);",
            "let save = FileDialog::save_bytes;",
        ],
        &[
            "azul_appkit::share::save_as(app, name, mime, bytes, |app, info, answer| Update::DoNothing);",
            "// FileDialog::save_bytes(name, mime, bytes)",
            "let op = \"save_bytes\";",
        ],
    )]
}

#[test]
fn no_app_saves_a_file_without_hearing_what_came_of_it() {
    Gate {
        name: "no app calls `FileDialog::save_bytes`: `azul_appkit::share::save_as` tells saved, cancelled and failed apart",
        roots: ROOTS,
        rules: rules(),
        budget: Budget(&[]),
        orphans: Orphans::Ignore,
    }
    .run();
}
