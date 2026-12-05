//! The examples of the Storage SDK page.
//!
//! The SDK is planned, so the examples show the planned API. `doc/storage_sdk/api.txt` lists that
//! API once. `doc/storage_sdk/use_cases.txt` lists the use cases as short steps. One printer per
//! language turns every use case into a program. A change of the API is one edit in `api.txt`.
//!
//! The model, the parser and the printers use only `std`, so they can be run on their own.

pub mod lang;
pub mod model;
pub mod parse;

use model::{Api, Case};

/// The planned API, as the build reads it.
pub static API_TEXT: &str = include_str!("../../../storage_sdk/api.txt");

/// The use cases, as the build reads them.
pub static USE_CASES_TEXT: &str = include_str!("../../../storage_sdk/use_cases.txt");

/// Every use case printed in every language.
pub struct Snippets {
    pub api: Api,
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
    Ok(Snippets { api, cases, rows })
}

/// The examples of the files in the repository.
pub fn embedded() -> Result<Snippets, String> {
    build(API_TEXT, USE_CASES_TEXT)
}

#[cfg(test)]
#[path = "mod_test.rs"]
mod mod_test;
