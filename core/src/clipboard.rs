//! What became of a copy that a callback asked for.
//!
//! `CallbackInfo::set_clipboard_content` only asks: the copy is made after the callback has returned, and some systems
//! say later still whether they took it. The answer comes as an event (`EventType::CopyAnswered`), and the callback of
//! that event reads it with `CallbackInfo::get_copy_answer`. An app that says "Copied" says it there. Example: a
//! recovery code that the clipboard refused stays on the screen, because the person has it nowhere else.

/// Why a copy is not on the clipboard.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopyRefusal {
    /// The content cannot be written in any form a clipboard takes (a picture that is not one, for example). The same
    /// copy will be refused again.
    Content,
    /// The system did not take it: another program holds the clipboard, the system denied it, or there is none here.
    /// A second try can work.
    System,
}

/// What became of a copy that a callback asked for, read with `CallbackInfo::get_copy_answer()`.
///
/// Match every variant by name: "accepted but not marked as a secret" is not the same answer as "accepted".
#[repr(C, u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopyAnswer {
    /// It is on the clipboard. A secret (`ClipboardContent::concealed`) carries the mark that keeps it out of clipboard
    /// histories.
    Accepted,
    /// A secret is on the clipboard, but without that mark: a clipboard history may keep it. Tell the person, and clear
    /// the clipboard sooner.
    AcceptedUnmarked,
    /// It is not on the clipboard: a paste gives what was copied before.
    Refused(CopyRefusal),
    /// The system did not say whether it took the copy.
    NotKnown,
}

impl_option!(
    CopyAnswer,
    OptionCopyAnswer,
    [Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash]
);
