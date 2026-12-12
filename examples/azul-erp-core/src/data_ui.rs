//! The files of `data/ui/`: the view definitions of the screens, the menu and the API index, packed
//! into the crate with `include_str!`.
//!
//! Lane L2 writes the files (its script normalises the view files of the old ERP into
//! `data/ui/`). This list is lane L1's: [`crate::registry::DataSet::embedded`] adds every entry as
//! `ui/<file name>`. A file that is not in the list is not in the data set.

/// The files of `data/ui/` as `("ui/<file name>", text)`. Empty until the files land.
#[must_use]
pub fn files() -> &'static [(&'static str, &'static str)] {
    &FILES
}

static FILES: [(&str, &str); 0] = [];

#[cfg(test)]
#[path = "data_ui_test.rs"]
mod data_ui_test;
