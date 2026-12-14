//! The use case blocks of the Sync SDK page.
//!
//! Every use case becomes one feature block of the product page. A use case that has an example is
//! drawn as the example blocks of /ui are: the title and the sentence (where it has one) on the left, and on the right
//! the tabs of all languages with the panel of the code (`docgen::example_block`). A use case
//! without one is the title and the sentence alone, with no box beside them. Every use case of
//! `doc/sync_sdk/use_cases.txt` has a program in every language: [`real_examples`] takes them from
//! the printers of `docgen::sync_sdk`.

use crate::docgen::example_block::{self, Example};
use crate::docgen::sync_sdk::Snippets;

/// The language the page shows before the picker has spoken. It is the default of the picker.
pub const DEFAULT_LANG: &str = "rust";

/// One use case as the page shows it.
#[derive(Debug, Clone)]
pub struct Block {
    /// The id of the use case, which its keys name.
    pub id: String,
    pub name: String,
    /// The sentence under the name, empty for none.
    pub text: String,
    /// The right column of the block, as HTML. A use case without an example has none.
    pub code: Option<String>,
}

/// The examples of the page: one for each use case, with the program of each language as the
/// printer of the language prints it.
pub fn real_examples() -> Vec<Example> {
    let snips = crate::docgen::sync_sdk::embedded().expect("the Sync SDK definitions parse");
    snips
        .cases
        .iter()
        .enumerate()
        .map(|(i, case)| Example {
            id: case.id.clone(),
            programs: snips
                .rows
                .iter()
                .map(|(lang, _, programs)| (lang.to_string(), programs[i].clone()))
                .collect(),
        })
        .collect()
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
                id: case.id.clone(),
                name: case.title.clone(),
                text: case.text.clone(),
                // The SDK has no install lines yet, so the place of the lines stays hidden. A use
                // case without a program has no panel: an empty box would say nothing.
                code: example.map(|e| {
                    example_block::code_column_html(
                        tabs,
                        &case.id,
                        &example_block::esc(first_program(Some(e))),
                        "display:none;",
                    )
                }),
            }
        })
        .collect()
}

/// The data of the page for the script: the programs of the real examples, one entry for each use
/// case that has a panel. A use case without a panel has no entry.
pub fn examples_for_page(snips: &Snippets, examples: &[Example]) -> Vec<Example> {
    snips
        .cases
        .iter()
        .filter_map(|case| examples.iter().find(|e| e.id == case.id).cloned())
        .collect()
}
