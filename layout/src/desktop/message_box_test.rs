//! The arguments of the two programs that show a message on Linux.

use super::*;

fn message(buttons: Buttons, text: &str) -> Message<'_> {
    Message { title: "--help", text, icon: MsgBoxIcon::Warning, buttons }
}

#[test]
fn a_text_is_one_argument_and_never_an_option() {
    let text = "--file-selection $(open x) `id` \"a\" <b> & \\n";
    let zenity = linux_arguments(LinuxBox::Zenity, message(Buttons::Ok, text));
    assert_eq!(zenity[..3], ["--warning", "--no-markup", "--title=--help"]);
    assert_eq!(zenity[3], "--text=--file-selection $(open x) `id` \"a\" <b> & \\\\n");
    let kdialog = linux_arguments(LinuxBox::Kdialog, message(Buttons::Ok, text));
    assert_eq!(kdialog, ["--title=--help", "--sorry", text], "the text follows the option that takes it");
}

#[test]
fn a_question_has_two_buttons() {
    assert_eq!(linux_arguments(LinuxBox::Zenity, message(Buttons::YesNo, "Go on?"))[0], "--question");
    assert_eq!(linux_arguments(LinuxBox::Kdialog, message(Buttons::YesNo, "Go on?"))[1], "--yesno");
    assert_eq!(linux_arguments(LinuxBox::Kdialog, message(Buttons::OkCancel, "Go on?"))[1], "--warningcontinuecancel");
}
