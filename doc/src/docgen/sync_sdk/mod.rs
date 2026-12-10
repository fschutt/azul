//! The examples of the Sync SDK page.
//!
//! The SDK is planned, so the examples show the planned API. `doc/sync_sdk/api.txt` lists that
//! API once. `doc/sync_sdk/use_cases.txt` lists the use cases as short steps. One printer per
//! language turns every use case into a program. A change of the API is one edit in `api.txt`.
//!
//! The model, the parser and the printers use only `std`, so they can be run on their own.

pub mod lang;
pub mod model;
pub mod parse;

use model::Case;

/// The planned API, as the build reads it.
pub static API_TEXT: &str = include_str!("../../../sync_sdk/api.txt");

/// The use cases, as the build reads them.
pub static USE_CASES_TEXT: &str = include_str!("../../../sync_sdk/use_cases.txt");

/// Every use case printed in every language.
pub struct Snippets {
    pub cases: Vec<Case>,
    /// One entry per language of [`lang::LANGS`], in its order: the id of the language and one
    /// program per use case, in the order of `cases`.
    pub rows: Vec<(&'static str, &'static str, Vec<String>)>,
}

/// Reads the two definitions and prints every example.
pub fn build(api_text: &str, cases_text: &str) -> Result<Snippets, String> {
    let api = parse::parse_api(api_text)?;
    let cases = parse::parse_cases(cases_text, &api)?;
    let rows = lang::LANGS
        .iter()
        .map(|l| {
            let programs = cases.iter().map(|c| (l.render)(&api, c)).collect();
            (l.id, l.ext, programs)
        })
        .collect();
    Ok(Snippets { cases, rows })
}

/// The examples of the files in the repository (in live mode, the files of the checkout).
pub fn embedded() -> Result<Snippets, String> {
    build(
        &crate::live_templates::data("sync_sdk/api.txt", API_TEXT),
        &crate::live_templates::data("sync_sdk/use_cases.txt", USE_CASES_TEXT),
    )
}

/// Writes every program of every language to `dir/<language>/<use case>.<extension>`, for the
/// checks that build them (`doc/sync_sdk/check_sdk_snippets.py`, `doc/sync_sdk/check_examples.py`).
/// The dashes of a use case id become underscores: a file name must be a module name in some
/// languages. Returns the number of files.
pub fn write_all(snippets: &Snippets, dir: &std::path::Path) -> Result<usize, String> {
    let mut written = 0;
    for (lang, ext, programs) in &snippets.rows {
        let folder = dir.join(lang);
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for (case, program) in snippets.cases.iter().zip(programs) {
            let file = folder.join(format!("{}.{ext}", case.id.replace('-', "_")));
            std::fs::write(&file, program).map_err(|e| format!("{}: {e}", file.display()))?;
            written += 1;
        }
    }
    Ok(written)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;

#[cfg(test)]
#[path = "beauty_test.rs"]
mod beauty_test;
