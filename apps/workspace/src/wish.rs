//! What AzWorkspace is started for: its window, a page of it, an update that an app asks for, or a folder that AzDrive wants deployed.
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
        }
    }

    /// Reads such a text. One that says nothing known is the window.
    pub fn of_text(text: &str) -> Wish {
        match text.split_once('\n') {
            Some(("screen", name)) => Wish::Screen(name.to_string()),
            Some(("update", key)) => Wish::Update(key.to_string()),
            Some(("deploy", folder)) if !folder.is_empty() => Wish::Deploy(folder.to_string()),
            Some(_) | None => Wish::Window,
        }
    }
}

#[cfg(test)]
#[path = "wish_test.rs"]
mod wish_test;
