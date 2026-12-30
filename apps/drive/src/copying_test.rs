//! What AzDrive says when the clipboard has answered, and what it keeps of a copy that was refused.

use azul::dom::CopyRefusal;
use azul_storage::testing::TempDir;

use super::*;
use crate::{scene::DriveScene, ClipboardItems, MessageKind};

const REFUSED: CopyAnswer = CopyAnswer::Refused(CopyRefusal::System);

fn window(tmp: &TempDir) -> DriveState {
    let mut s = DriveScene {
        sandbox: Some(tmp.path().join("sandbox").to_string_lossy().into_owned()),
        ..DriveScene::default()
    }
    .into_state()
    .expect("an empty scene makes a state");
    s.toasts.clear();
    s.message = None;
    s
}

/// The newest toast, with its kind.
fn toast(s: &DriveState) -> Option<(MessageKind, Text)> {
    s.toasts.list.last().map(|notice| (notice.message.kind, notice.message.text.clone()))
}

fn error(s: &DriveState) -> Option<Text> {
    s.message.as_ref().map(|message| message.text.clone())
}

#[test]
fn copied_is_said_only_when_the_clipboard_has_it() {
    let tmp = TempDir::new("copy-answers");
    let said = || Text::key("azdrive-weblink-copied");

    let mut s = window(&tmp);
    answered(&mut s, Copied::Success(said()), CopyAnswer::Accepted);
    assert!(toast(&s) == Some((MessageKind::Success, said())) && error(&s).is_none());

    let mut s = window(&tmp);
    answered(&mut s, Copied::Success(said()), REFUSED);
    assert!(toast(&s).is_none(), "it is not copied");
    assert!(error(&s) == Some(Text::key("kit-clip-refused")));

    for (answer, key) in [(CopyAnswer::AcceptedUnmarked, "kit-clip-unmarked"), (CopyAnswer::NotKnown, "kit-clip-not-known")] {
        let mut s = window(&tmp);
        answered(&mut s, Copied::Info(said()), answer);
        assert!(toast(&s) == Some((MessageKind::Warning, Text::key(key))), "{answer:?}");
    }

    let mut s = window(&tmp);
    answered(&mut s, Copied::Quietly, CopyAnswer::Accepted);
    assert!(toast(&s).is_none() && error(&s).is_none());
}

/// A paste takes files of the system's clipboard before the ones that were copied here, so refused files would paste as older ones.
#[test]
fn files_that_the_clipboard_refused_are_not_pasted() {
    let tmp = TempDir::new("copy-refused-files");
    let mut s = window(&tmp);
    let items = |cut| Some(ClipboardItems { drive: String::from("home"), items: Vec::new(), cut });
    let files = || Copied::Files(Text::key("azdrive-clipboard-copied"));

    s.clipboard = items(false);
    answered(&mut s, files(), CopyAnswer::NotKnown);
    assert!(s.clipboard.is_some());
    answered(&mut s, files(), REFUSED);
    assert!(s.clipboard.is_none());

    s.clipboard = items(true);
    answered(&mut s, files(), REFUSED);
    assert!(s.clipboard.is_some(), "a cut since then is this window's own");
}

/// The recovery code shows only on its sheet: a refused copy says so there, and the code stays.
#[cfg(feature = "encryption")]
#[test]
fn a_refused_recovery_code_stays_on_its_sheet() {
    use crate::{
        encryption::{Dialog, Sheet},
        Popup,
    };

    let _words = crate::l10n::in_english();
    let tmp = TempDir::new("copy-refused-code");
    let mut s = window(&tmp);
    let code = azul_storage::crypto::keys::RecoveryCode::from_bytes([0x5A; 16]).to_text();
    s.popup.open(Popup::Encryption(Dialog::Sheet(Sheet::new("d_new", code.clone()))));
    let what = |drive: &str| Copied::RecoveryCode { drive_id: drive.to_string() };
    let sheet = |s: &DriveState| match s.popup.as_ref() {
        Some(Popup::Encryption(Dialog::Sheet(sheet))) => (sheet.copied_note(), sheet.code == code && !sheet.checking),
        _ => panic!("the sheet is closed"),
    };

    answered(&mut s, what("d_other"), CopyAnswer::Accepted);
    assert_eq!(sheet(&s), (String::new(), true), "the code of another drive");
    answered(&mut s, what("d_new"), REFUSED);
    let (note, shows) = sheet(&s);
    assert!(note.starts_with("Not copied") && shows, "{note}");
    answered(&mut s, what("d_new"), CopyAnswer::Accepted);
    assert!(sheet(&s).0.contains("cleared in a minute"));
}
