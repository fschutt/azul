//! The use case blocks of the Sync SDK page.
//!
//! Every use case becomes one feature block of the product page, drawn as the example blocks of
//! /ui are: the title and the sentence on the left, and on the right the tabs of all languages with
//! the panel of the code (`docgen::example_block`). A tab that has no real example shows an empty
//! panel. The SDK is not in api.json yet, so no example is made up: [`real_examples`] lists the
//! examples that are files of the repository, and every other panel stays empty.

use crate::docgen::example_block::{self, Example};
use crate::docgen::sync_sdk::Snippets;
use crate::live_templates;

/// The language the page shows before the picker has spoken. It is the default of the picker.
pub const DEFAULT_LANG: &str = "rust";

/// One use case as the page shows it.
#[derive(Debug, Clone)]
pub struct Block {
    pub name: String,
    pub text: String,
    /// The right column of the block, as HTML.
    pub code: String,
}

/// The use case that has a real example.
const REAL_CASE: &str = "sync-folder";

/// The files of the real example, one for each language of the bar, in its order: the id of the
/// language, the path of the file seen from `doc/` (what the local run reads) and the file as
/// compiled in. The Rust file is the program that runs against azcloud-kit
/// (`cargo run -p azcloud-kit --example sync-folder`). The others are the files under
/// `examples/sync-sdk`, which a test keeps equal to what the printer of the language prints.
static REAL_FILES: &[(&str, &str, &str)] = &[
    ("python", "../examples/sync-sdk/python/sync-folder.py", include_str!("../../../../examples/sync-sdk/python/sync-folder.py")),
    ("c", "../examples/sync-sdk/c/sync-folder.c", include_str!("../../../../examples/sync-sdk/c/sync-folder.c")),
    ("cpp03", "../examples/sync-sdk/cpp03/sync-folder.cpp", include_str!("../../../../examples/sync-sdk/cpp03/sync-folder.cpp")),
    ("cpp11", "../examples/sync-sdk/cpp11/sync-folder.cpp", include_str!("../../../../examples/sync-sdk/cpp11/sync-folder.cpp")),
    ("cpp14", "../examples/sync-sdk/cpp14/sync-folder.cpp", include_str!("../../../../examples/sync-sdk/cpp14/sync-folder.cpp")),
    ("cpp17", "../examples/sync-sdk/cpp17/sync-folder.cpp", include_str!("../../../../examples/sync-sdk/cpp17/sync-folder.cpp")),
    ("cpp20", "../examples/sync-sdk/cpp20/sync-folder.cpp", include_str!("../../../../examples/sync-sdk/cpp20/sync-folder.cpp")),
    ("cpp23", "../examples/sync-sdk/cpp23/sync-folder.cpp", include_str!("../../../../examples/sync-sdk/cpp23/sync-folder.cpp")),
    ("rust", "../examples/azcloud-kit/examples/sync-folder.rs", include_str!("../../../../examples/azcloud-kit/examples/sync-folder.rs")),
    ("csharp", "../examples/sync-sdk/csharp/sync-folder.cs", include_str!("../../../../examples/sync-sdk/csharp/sync-folder.cs")),
    ("java", "../examples/sync-sdk/java/sync-folder.java", include_str!("../../../../examples/sync-sdk/java/sync-folder.java")),
    ("kotlin", "../examples/sync-sdk/kotlin/sync-folder.kt", include_str!("../../../../examples/sync-sdk/kotlin/sync-folder.kt")),
    ("lua", "../examples/sync-sdk/lua/sync-folder.lua", include_str!("../../../../examples/sync-sdk/lua/sync-folder.lua")),
    ("ruby", "../examples/sync-sdk/ruby/sync-folder.rb", include_str!("../../../../examples/sync-sdk/ruby/sync-folder.rb")),
    ("node", "../examples/sync-sdk/node/sync-folder.js", include_str!("../../../../examples/sync-sdk/node/sync-folder.js")),
    ("ocaml", "../examples/sync-sdk/ocaml/sync-folder.ml", include_str!("../../../../examples/sync-sdk/ocaml/sync-folder.ml")),
    ("zig", "../examples/sync-sdk/zig/sync-folder.zig", include_str!("../../../../examples/sync-sdk/zig/sync-folder.zig")),
    ("go", "../examples/sync-sdk/go/sync-folder.go", include_str!("../../../../examples/sync-sdk/go/sync-folder.go")),
    ("pascal", "../examples/sync-sdk/pascal/sync-folder.pas", include_str!("../../../../examples/sync-sdk/pascal/sync-folder.pas")),
    ("scala", "../examples/sync-sdk/scala/sync-folder.scala", include_str!("../../../../examples/sync-sdk/scala/sync-folder.scala")),
    ("fortran", "../examples/sync-sdk/fortran/sync-folder.f90", include_str!("../../../../examples/sync-sdk/fortran/sync-folder.f90")),
    ("haskell", "../examples/sync-sdk/haskell/sync-folder.hs", include_str!("../../../../examples/sync-sdk/haskell/sync-folder.hs")),
    ("d", "../examples/sync-sdk/d/sync-folder.d", include_str!("../../../../examples/sync-sdk/d/sync-folder.d")),
    ("crystal", "../examples/sync-sdk/crystal/sync-folder.cr", include_str!("../../../../examples/sync-sdk/crystal/sync-folder.cr")),
    ("swift", "../examples/sync-sdk/swift/sync-folder.swift", include_str!("../../../../examples/sync-sdk/swift/sync-folder.swift")),
];

/// The examples that exist as real programs, by the id of their use case: the files of the
/// repository, read from the checkout in a local run.
pub fn real_examples() -> Vec<Example> {
    let programs = REAL_FILES
        .iter()
        .map(|&(lang, path, compiled)| {
            (lang.to_string(), live_templates::data(path, compiled).into_owned())
        })
        .collect();
    vec![Example { id: REAL_CASE.to_string(), programs }]
}

/// The program that shows in a block before the script runs: the one of the default language.
fn first_program<'a>(example: Option<&'a Example>) -> &'a str {
    example
        .and_then(|e| e.programs.iter().find(|(lang, _)| lang == DEFAULT_LANG))
        .map(|(_, program)| program.as_str())
        .unwrap_or("")
}

/// The use cases of the page, in order. `tabs` is the row of the language buttons.
pub fn blocks(snips: &Snippets, examples: &[Example], tabs: &str) -> Vec<Block> {
    snips
        .cases
        .iter()
        .map(|case| {
            let example = examples.iter().find(|e| e.id == case.id);
            Block {
                name: case.title.clone(),
                text: case.text.clone(),
                // The SDK has no install lines yet, so the place of the lines stays hidden.
                code: example_block::code_column_html(
                    tabs,
                    &case.id,
                    &example_block::esc(first_program(example)),
                    "display:none;",
                ),
            }
        })
        .collect()
}

/// The data of the page for the script: the programs of the real examples, and an empty entry for
/// every other use case so that its panel is found.
pub fn examples_for_page(snips: &Snippets, examples: &[Example]) -> Vec<Example> {
    snips
        .cases
        .iter()
        .map(|case| {
            examples
                .iter()
                .find(|e| e.id == case.id)
                .cloned()
                .unwrap_or_else(|| Example {
                    id: case.id.clone(),
                    programs: Vec::new(),
                })
        })
        .collect()
}
