//! What a box with a sentence and one or two buttons shows. The box itself is the system's ([`super::native_dialog::message`]).

use super::dialogs::MsgBoxIcon;

/// The buttons of a box. The first is the one that agrees.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buttons {
    Ok,
    OkCancel,
    YesNo,
}

/// What a box shows. The texts are shown as they are, also quotation marks, `<` and `&`.
#[derive(Debug, Clone, Copy)]
pub struct Message<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub icon: MsgBoxIcon,
    pub buttons: Buttons,
}
