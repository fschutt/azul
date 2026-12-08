//! The use case blocks of the Sync SDK page.
//!
//! Every use case becomes one feature block of the product page, drawn as the example blocks of
//! /ui are: the title and the sentence on the left, and on the right the tabs of all languages with
//! the panel of the code (`docgen::example_block`). A tab that has no real example shows an empty
//! panel. The SDK is not in api.json yet, so no example is made up: [`real_examples`] lists the
//! examples that were compiled against the real code, and every other panel stays empty.

use crate::docgen::example_block::{self, Example};
use crate::docgen::sync_sdk::Snippets;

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

/// The examples that exist as real programs, by the id of their use case. None yet: the first one
/// comes from the files under `examples/`.
pub fn real_examples() -> Vec<Example> {
    Vec::new()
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
