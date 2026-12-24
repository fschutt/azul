//! What AzWorkspace is started for: its window, a page of it, an update that an app asks for, or a folder of AzDrive: a website that is deployed or
//! rolled out, or CI jobs that are run.
//!
//! One AzWorkspace at a time works on the files of the workspace (`azul_appkit::one_program`): a second start hands its wish to the window that
//! is open already, as a short text, and ends.

/// What a start is for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use]
pub enum Wish {
    #[default]
    Window,
    /// The section with this name (`--screen`).
    Screen(String),
    /// The staged update of the app with this key (`--apply`).
    Update(String),
    /// This folder on a page (`--deploy`).
    Deploy(String),
    /// The same, and then to a few of the visitors first (`--rollout`).
    RollOut(String),
    /// The CI jobs of this folder (`--ci`).
    Jobs(String),
}

impl Wish {
    /// The text for the window that is open already. Empty: it only comes to the front.
    #[must_use]
    pub fn text(&self) -> String {
        match self {
            Wish::Window => String::new(),
            Wish::Screen(name) => format!("screen\n{name}"),
            Wish::Update(key) => format!("update\n{key}"),
            Wish::Deploy(folder) => format!("deploy\n{folder}"),
            Wish::RollOut(folder) => format!("rollout\n{folder}"),
            Wish::Jobs(folder) => format!("ci\n{folder}"),
        }
    }

    /// Reads such a text; `None` for one that says nothing this version knows.
    #[must_use]
    pub fn of_text(text: &str) -> Option<Wish> {
        match text.split_once('\n') {
            Some(("screen", name)) if !name.is_empty() => Some(Wish::Screen(name.to_string())),
            Some(("update", key)) if !key.is_empty() => Some(Wish::Update(key.to_string())),
            Some(("deploy", folder)) if !folder.is_empty() => Some(Wish::Deploy(folder.to_string())),
            Some(("rollout", folder)) if !folder.is_empty() => Some(Wish::RollOut(folder.to_string())),
            Some(("ci", folder)) if !folder.is_empty() => Some(Wish::Jobs(folder.to_string())),
            None if text.is_empty() => Some(Wish::Window),
            Some(_) | None => None,
        }
    }
}

#[cfg(test)]
#[path = "wish_test.rs"]
mod wish_test;
