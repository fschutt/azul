//! The editor's two panes. The pane that has the focus shows the file in front (the tab that is active, with its
//! own carets and scroll); [`Panes`] is the other one: the file it shows and its carets and scroll. A focus move
//! swaps the two, so every command that acts on "the file in front" acts on the pane the user is in.

/// A command on the panes: the ones of Emacs's windows, in the words of a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneCommand {
    /// A second pane with the file in front, the focus in it.
    SplitRight,
    /// The focus in the other pane (a second pane is made when there is none).
    OtherWindow,
    /// The other pane closed.
    OnlyThisWindow,
    /// A file picked from the folder, opened in the other pane.
    FindFileOtherWindow,
    /// An open file picked, shown in the other pane.
    SwitchBufferOtherWindow,
}

/// Every pane command, in the order the palette lists them.
pub static ALL: [PaneCommand; 5] = [
    PaneCommand::SplitRight,
    PaneCommand::OtherWindow,
    PaneCommand::OnlyThisWindow,
    PaneCommand::FindFileOtherWindow,
    PaneCommand::SwitchBufferOtherWindow,
];

impl PaneCommand {
    /// Its id (what a keymap binds a chord to, and `AZCODE_COMMAND` says).
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            PaneCommand::SplitRight => "split-right",
            PaneCommand::OtherWindow => "other-window",
            PaneCommand::OnlyThisWindow => "only-this-window",
            PaneCommand::FindFileOtherWindow => "find-file-other-window",
            PaneCommand::SwitchBufferOtherWindow => "switch-buffer-other-window",
        }
    }

    /// The key of its words.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            PaneCommand::SplitRight => "azcode-pane-split-right",
            PaneCommand::OtherWindow => "azcode-pane-other-window",
            PaneCommand::OnlyThisWindow => "azcode-pane-only-this-window",
            PaneCommand::FindFileOtherWindow => "azcode-pane-find-file-other-window",
            PaneCommand::SwitchBufferOtherWindow => "azcode-pane-switch-buffer-other-window",
        }
    }

    /// Its icon (a Material Icons name).
    #[must_use]
    pub const fn icon(self) -> &'static str {
        match self {
            PaneCommand::SplitRight => "vertical_split",
            PaneCommand::OtherWindow => "swap_horiz",
            PaneCommand::OnlyThisWindow => "fullscreen",
            PaneCommand::FindFileOtherWindow => "file_open",
            PaneCommand::SwitchBufferOtherWindow => "tab",
        }
    }

    /// Whether it needs a file in front: all do, a pane shows a file.
    #[must_use]
    pub const fn needs_file(self) -> bool {
        true
    }
}

/// The pane that does not have the focus. `V` is what the editor keeps of a view (its carets and its scroll).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Panes<V> {
    /// The identity of the tab of the file it shows (a document's `ident`, what [`crate::workspace::TabDoc::key`] says).
    pub ident: String,
    /// Its carets and scroll in that file.
    pub view: V,
    /// Whether it is the pane on the right (the other one is on the left).
    pub other_right: bool,
}

impl<V: Clone> Panes<V> {
    /// A second pane showing the file `ident` with `view`, the focus moved into it: the new pane is on the right and the
    /// one that was there stays on the left, out of focus.
    #[must_use]
    pub fn split(ident: &str, view: &V) -> Panes<V> {
        Panes { ident: ident.to_string(), view: view.clone(), other_right: false }
    }

    /// The focus moves to this pane: it becomes the one in front, and the pane that was in front (`front_ident` with
    /// `front_view`) takes its place here. Returns what is now in front: the file's identity and its view.
    pub fn swap(&mut self, front_ident: &str, front_view: &V) -> (String, V) {
        let now = (std::mem::replace(&mut self.ident, front_ident.to_string()), std::mem::replace(&mut self.view, front_view.clone()));
        self.other_right = !self.other_right;
        now
    }
}

#[cfg(test)]
#[path = "panes_test.rs"]
mod tests;
