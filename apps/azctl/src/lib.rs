//! AzCtl: the Azlin operator console. The window comes in the next commit; this one holds the
//! pure modules' signatures and their tests.

pub mod actions;
pub mod args;
pub mod format;
pub mod model;
pub mod pages;
pub mod runner;

use azul_appkit::args::AppSpec;

/// The screens `--screen` opens: the pages' names.
pub const SCREENS: [&str; 11] = [
    "overview",
    "connections",
    "capacity",
    "logs",
    "disks",
    "network",
    "selftest",
    "keys",
    "customers",
    "releases",
    "settings",
];

/// What azul-appkit's switches know about AzCtl.
pub const SPEC: AppSpec = AppSpec {
    name: "AzCtl",
    binary: "AzCtl",
    summary: "the Azlin operator console: azctl's commands in a window",
    screens: &SCREENS,
    files_help: "",
};

/// The app's start.
pub fn start() {
    todo!()
}

#[cfg(test)]
mod tests {
    //! No azul types here.

    use super::*;
    use crate::pages::Page;

    #[test]
    fn every_page_is_a_screen_in_the_sidebars_order() {
        let names: Vec<&str> = Page::ALL.iter().map(|p| p.name()).collect();
        assert_eq!(names, SCREENS);
    }
}
