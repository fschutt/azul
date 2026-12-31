//! The page on which this device comes into an account on Azlin servers. No server is asked.

use super::*;
use crate::testutil::{MailFolder, TempDir};

const ADA: &str = "ada@example.org";

/// The wizard on its second page, with an Azlin account and no drive token.
fn at_the_drive(dir: &TempDir, at: DriveAt) -> MailApp {
    let mut s = crate::test_app(dir.folder(), Vec::new());
    crate::ui_account::open_wizard(&mut s, None);
    let editor = s.editor.as_mut().unwrap();
    editor.form.email = String::from(ADA);
    editor.form.azlin = true;
    editor.form.drive_at = at;
    editor.step = 1;
    s
}

fn page(s: &MailApp) -> &Page {
    &s.editor.as_ref().unwrap().space
}

fn error(s: &MailApp) -> &str {
    &s.editor.as_ref().unwrap().error
}

fn ada() -> String {
    account::account_id(ADA).unwrap()
}

#[test]
fn a_new_code_needs_an_address_and_only_one_thread_is_at_work() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("space-page-begin");
    let mut s = at_the_drive(&dir, DriveAt::Servers);
    s.editor.as_mut().unwrap().form.email.clear();
    assert!(job_of(&mut s, Does::Connect).is_none());
    assert_eq!(error(&s), t("azmail-acct-enter-address"));

    s.editor.as_mut().unwrap().form.email = String::from(ADA);
    assert!(job_of(&mut s, Does::Continue).is_none(), "there is no code to go on with");
    let job = job_of(&mut s, Does::Connect);
    assert!(matches!(job, Some(IoJob::SpaceBegin { ref account_id, .. }) if *account_id == ada()));
    assert!(job_of(&mut s, Does::Connect).is_none(), "the first one is not back yet");
    assert_eq!(error(&s), "");
}

#[test]
fn a_device_in_the_account_belongs_to_one_address() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("space-page-in");
    let mut s = at_the_drive(&dir, DriveAt::Servers);
    let _job = job_of(&mut s, Does::Connect);
    begun(&mut s, &ada(), Ok(Begun::In(Counts::Now)));
    assert!(page(&s).is_in(&ada()) && !page(&s).busy);
    assert!(!page(&s).is_in("ben@example.org"), "another address in the form is another account");

    // An answer about an account that is not on the page any more changes the page in no way.
    begun(&mut s, "ben@example.org", Err(NotBegun::Other(Phrase::new("azmail-space-offline"))));
    assert!(page(&s).is_in(&ada()));
    assert_eq!(error(&s), "");
}

/// A colleague has let the device in. The person can save the account today, and Send / Receive goes on by itself tomorrow.
#[test]
fn a_device_that_waits_is_let_in_and_the_page_says_from_when_on_it_counts() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("space-page-waits");
    let mut s = at_the_drive(&dir, DriveAt::Servers);
    let _job = job_of(&mut s, Does::Connect);
    // the 30th of September 2026, around noon
    let counts = Counts::From(Some(1_790_769_600));
    heard(&mut s, &ada(), Ok(counts));
    assert!(page(&s).is_in(&ada()));
    assert_eq!(page(&s).counts(&ada()), Some(counts));
    assert_eq!(page(&s).counts("ben@example.org"), None);
    assert!(stand(counts).contains("30 Sep 2026"), "{}", stand(counts));
    for other in [Counts::Now, Counts::From(None), Counts::From(Some(u64::MAX))] {
        assert!(!stand(other).is_empty(), "{other:?}");
    }
}

#[test]
fn a_device_that_still_sends_keeps_its_account() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("space-page-sends");
    let mut s = at_the_drive(&dir, DriveAt::Servers);
    let _job = job_of(&mut s, Does::Connect);
    begun(&mut s, &ada(), Err(NotBegun::StillSends(2)));
    assert_eq!(error(&s), t_args("azmail-space-still-sends", &[("count", Arg::from(2_usize))]));
    assert!(!page(&s).busy);
}

/// Ada deleted her account, and AzMail still has it. The storage has no proof for its word, so AzMail asks her before it deletes the keys.
#[test]
fn a_closed_account_goes_only_when_the_person_says_so() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("space-page-closed");
    let mut s = at_the_drive(&dir, DriveAt::Servers);
    assert!(job_of(&mut s, Does::Remove).is_none(), "nobody has asked her yet");
    let first = job_of(&mut s, Does::Connect);
    assert!(matches!(first, Some(IoJob::SpaceBegin { if_closed: IfClosed::Ask, .. })));
    begun(&mut s, &ada(), Err(NotBegun::Closed));
    assert!(page(&s).asks_about_closed(&ada()) && !page(&s).asks_about_closed("ben@example.org"));
    assert!(!page(&s).is_in(&ada()) && !page(&s).busy);
    assert_eq!(error(&s), "", "the question stands on the page");

    let second = job_of(&mut s, Does::Remove);
    assert!(matches!(second, Some(IoJob::SpaceBegin { if_closed: IfClosed::Remove, .. })));
}

#[test]
fn the_page_says_why_a_line_did_not_do() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("space-page-line");
    let mut s = at_the_drive(&dir, DriveAt::Servers);
    let _job = job_of(&mut s, Does::Connect);
    for (why, said) in [
        (NotConnected::NotTheLine, t("azmail-space-no-line")),
        (NotConnected::NotLetIn, t("azmail-space-not-let-in")),
        (
            NotConnected::Other(Phrase::new("azmail-space-not-connected").arg("why", "the disk is full")),
            t_args("azmail-space-not-connected", &[("why", Arg::from("the disk is full"))]),
        ),
    ] {
        heard(&mut s, &ada(), Err(why));
        assert_eq!(error(&s), said);
        assert!(!page(&s).is_in(&ada()) && !page(&s).busy);
    }
    heard(&mut s, &ada(), Ok(Counts::Now));
    assert!(page(&s).is_in(&ada()));
}

#[cfg(feature = "encryption")]
#[test]
fn a_code_stays_on_the_page_until_the_address_is_another_one() {
    let _words = crate::l10n::in_english();
    let dir = TempDir::new("space-page-code");
    let mut s = at_the_drive(&dir, DriveAt::Servers);
    let Some(IoJob::SpaceBegin { account_id, mailboxes, place, if_closed }) = job_of(&mut s, Does::Connect) else {
        panic!("no code was asked for");
    };
    begun(&mut s, &account_id, crate::space_mail::begin(&mailboxes, &place, if_closed));
    assert!(page(&s).coming(&ada()).is_some(), "{}", error(&s));

    let editor = s.editor.as_mut().unwrap();
    editor.space.line = String::from("azlin://…");
    editor.form.email = String::from("ben@example.org");
    assert!(job_of(&mut s, Does::Continue).is_none(), "the code is Ada's");
    s.editor.as_mut().unwrap().form.email = String::from(ADA);
    let job = job_of(&mut s, Does::Continue);
    assert!(matches!(job, Some(IoJob::SpaceHears { ref line, .. }) if line == "azlin://…"));
}
