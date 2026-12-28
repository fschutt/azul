//! Two people write to each other, with the real engine, a keyring in memory and an SMTP server on this
//! computer: what goes out, what is shown, and what is left on the disk.

use std::{
    io::{BufRead, BufReader, Write},
    path::Path,
    thread::JoinHandle,
};

use azmail_crypt::{
    display::Seal as Signed,
    wkd::{Answer, Fetch, Url},
};
use azul_storage::keyring::MemoryKeyring;

use super::*;
use crate::{
    compose::ComposeKind,
    send::{self, SendRoute, SendSettings, SendStatus, TlsPolicy},
    testutil::{MailFolder, TempDir},
    ui_crypt::{hold, Hold, Tone},
};

const NOW: i64 = 1_790_000_000;
const ADA: &str = "Ada Lovelace <ada@example.org>";
const BEN: &str = "Ben <ben@example.net>";
/// Words that must never be on a disk or on the wire.
const SECRET: &str = "the bulbs are under the shed";
const SUBJECT: &str = "Garden secret";

struct Nobody;

impl Fetch for Nobody {
    fn get(&mut self, _: &Url, _: usize) -> Answer {
        Answer::Response { status: 404, location: None, body: Vec::new() }
    }
}

/// A person with an account, a folder of their own and a keyring.
struct Person {
    dir: TempDir,
    desk: Desk,
    from: &'static str,
}

impl Person {
    fn new(name: &str, from: &'static str) -> Person {
        let dir = TempDir::new(name);
        let desk = Desk { root: dir.folder(), account_id: name.to_string(), ring: Arc::new(MemoryKeyring::new()) };
        Person { dir, desk, from }
    }

    fn with_key(name: &str, from: &'static str) -> Person {
        let person = Person::new(name, from);
        person.does(&KeyWork::Create { user_id: from.to_string() }).unwrap();
        person
    }

    fn address(&self) -> String {
        address::single(self.from).unwrap()
    }

    fn does(&self, what: &KeyWork) -> Result<KeyDone, Error> {
        work(&self.desk, &self.address(), what, NOW, &mut Nobody).0
    }

    fn known(&self) -> Known {
        load(&self.desk.root, &self.desk.account_id)
    }

    fn own(&self) -> Cert {
        self.known().own_for(&self.address(), NOW).unwrap().cert.clone()
    }

    fn opens(&self, raw: &[u8], from: &str) -> Opened {
        open(&self.desk, &Opening { path: "x".into(), raw: Arc::new(raw.to_vec()), from: from.into(), sent: NOW, learn: true }, NOW)
    }

    fn order(&self, mail: &OutgoingMail, sign: bool, encrypt: bool) -> Seal {
        let known = self.known();
        let both: Vec<String> = mail.to.iter().chain(&mail.cc).cloned().collect();
        let ((to_and_cc, none), (bcc, none_hidden)) = (parties(&known, &both, NOW), parties(&known, &mail.bcc, NOW));
        assert!(!encrypt || (none.is_empty() && none_hidden.is_empty()), "{none:?} {none_hidden:?}");
        Seal { desk: self.desk.clone(), sign, encrypt, own: self.own(), address: self.address(), to_and_cc, bcc }
    }

    /// The names of the files whose bytes have `word`.
    fn files_with(&self, word: &str) -> Vec<String> {
        let mut found = Vec::new();
        walk(&self.dir.0, &mut |path, bytes| {
            if bytes.windows(word.len()).any(|w| w == word.as_bytes()) {
                found.push(path.display().to_string());
            }
        });
        found
    }
}

fn walk(folder: &Path, look: &mut dyn FnMut(&Path, &[u8])) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk(&path, look);
        } else if let Ok(bytes) = std::fs::read(&path) {
            look(&path, &bytes);
        }
    }
}

fn mail(from: &str, to: &str) -> OutgoingMail {
    OutgoingMail {
        from: from.into(),
        to: vec![to.into()],
        subject: SUBJECT.into(),
        text_body: format!("Hi,\n\n{SECRET}\n"),
        html_body: Some(format!("<html><body><p>{SECRET}</p></body></html>")),
        ..OutgoingMail::default()
    }
}

fn view_of(opened: &Opened) -> MessageView {
    opened.shown.as_ref().unwrap().main_view(None).unwrap()
}

fn bar_of(opened: &Opened) -> Bar {
    opened.shown.as_ref().unwrap().bar.clone().unwrap()
}

/// A mail server on this computer that takes `count` mails, one connection each. It answers with all it was
/// told: (the RCPT lines, the message).
fn mail_server(count: usize) -> (u16, JoinHandle<Vec<(String, String)>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let mut taken = Vec::new();
        for stream in listener.incoming().take(count) {
            let mut out = stream.unwrap();
            let mut lines = BufReader::new(out.try_clone().unwrap()).lines().map_while(Result::ok);
            let (mut to, mut message) = (String::new(), String::new());
            out.write_all(b"220 test\r\n").unwrap();
            while let Some(line) = lines.next() {
                let answer = match line.split([' ', ':']).next().unwrap() {
                    "DATA" => {
                        out.write_all(b"354 go\r\n").unwrap();
                        for line in lines.by_ref().take_while(|line| line != ".") {
                            message += &line;
                            message += "\r\n";
                        }
                        "250 queued"
                    }
                    "RCPT" => {
                        to += &line;
                        "250 ok"
                    }
                    "QUIT" => break,
                    _ => "250 ok",
                };
                out.write_all(format!("{answer}\r\n").as_bytes()).unwrap();
            }
            taken.push((to, message));
        }
        taken
    });
    (port, server)
}

/// Ada and Ben know each other's key.
fn friends(name: &str) -> (Person, Person) {
    let (ada, ben) = (Person::with_key(&format!("{name}-ada"), ADA), Person::with_key(&format!("{name}-ben"), BEN));
    for (one, other) in [(&ada, &ben), (&ben, &ada)] {
        let file = public_file(&other.own()).into_bytes();
        assert!(matches!(one.does(&KeyWork::Import { file, passphrase: None, mine: false }), Ok(KeyDone::Imported { own: 0, contacts, .. }) if contacts == [other.address()]));
    }
    (ada, ben)
}

#[test]
fn a_first_mail_brings_the_key_and_the_answer_is_encrypted() {
    let (ada, ben) = (Person::with_key("crypt-first-ada", ADA), Person::with_key("crypt-first-ben", BEN));
    let hello = mail(ADA, BEN);
    let plain = seal(&ada.order(&hello, false, false), &hello, NOW).unwrap();
    assert_eq!(plain.copies.len(), 1);
    let opened = ben.opens(&plain.copies[0].bytes, ADA);
    assert_eq!(opened.offer, Some(Offer::First));
    assert!(opened.shown.unwrap().bar.is_none(), "an ordinary mail has no bar");
    let answer = mail(BEN, ADA);
    let sealed = seal(&ben.order(&answer, true, true), &answer, NOW).unwrap();
    let text = String::from_utf8(sealed.copies[0].bytes.clone()).unwrap();
    assert!(!text.contains(SECRET) && !text.contains(SUBJECT) && text.contains("Subject: ...\r\n"), "{text}");
    // Ada has never seen a key of Ben: it is in this very mail, so the signature proves nothing yet and is not green.
    let opened = ada.opens(&sealed.copies[0].bytes, BEN);
    assert_eq!(
        (bar_of(&opened).lock, bar_of(&opened).seal),
        (Lock::Encrypted, Signed::Signed { address: "ben@example.net".into(), verified: false })
    );
    let _words = crate::l10n::in_english();
    assert!(crate::ui_crypt::lines(&bar_of(&opened)).iter().all(|line| line.tone == Tone::Plain));
    let view = view_of(&opened);
    assert_eq!(view.subject, SUBJECT);
    assert!(view.text.contains(SECRET));
    let shown = opened.shown.unwrap();
    assert!(!shown.is_usual() && !shown.rules.keep_text && shown.rules.answer_encrypted);
}

#[test]
fn nothing_of_an_encrypted_mail_is_left_readable_on_the_disk() {
    let (ada, ben) = friends("crypt-disk");
    let (port, server) = mail_server(2);
    let settings = SendSettings { route: SendRoute::Smtp { host: "127.0.0.1".into(), port }, tls: TlsPolicy::Off, ..SendSettings::default() };
    let mut letter = mail(ADA, BEN);
    letter.bcc = vec!["dan@example.com".into()];
    let dan = Person::with_key("crypt-disk-dan", "Dan <dan@example.com>");
    ada.does(&KeyWork::Import { file: public_file(&dan.own()).into_bytes(), passphrase: None, mine: false }).unwrap();
    // The crash copy and the draft, as the message window writes them.
    let keep = crate::ui_crypt::Keep::Sealed(Box::new(ada.own()));
    let draft = keep.bytes(crate::compose::draft_bytes(&letter, NOW), NOW).unwrap();
    let recovery = crate::recovery::Recovery::create(&ada.desk.root, &ada.desk.account_id, "run", 1);
    recovery.write(&draft).unwrap();
    crate::compose::save_draft(&account::account_dir(&ada.desk.root, &ada.desk.account_id), None, &draft, NOW).unwrap();
    // The Outbox while it is sent, Sent after it.
    let sealed = seal(&ada.order(&letter, true, true), &letter, NOW).unwrap();
    let mut in_outbox = Vec::new();
    let status = send::send_sealed(&ada.desk.root, &ada.desk.account_id, &settings, &sealed, None, &mut || {
        in_outbox = [SECRET, SUBJECT, "dan@example.com"].iter().map(|w| ada.files_with(w)).collect()
    });
    assert!(matches!(status, SendStatus::Sent { .. }), "{status:?}");
    assert!(in_outbox[0].is_empty() && in_outbox[1].is_empty(), "{in_outbox:?}");
    // The envelope of the Bcc copy names its recipient, and the key book has the contact. No message does.
    assert!(in_outbox[2].iter().all(|f| f.ends_with(".json")), "{in_outbox:?}");
    for word in [SECRET, SUBJECT] {
        assert!(ada.files_with(word).is_empty(), "{word}: {:?}", ada.files_with(word));
    }
    assert!(ada.files_with("BEGIN PGP MESSAGE").len() >= 3, "the draft, the crash copy and Sent are there");
    assert!(ada.files_with("PRIVATE KEY").is_empty());
    // What the server got.
    let taken = server.join().unwrap();
    assert!(
        taken[0].0.contains("ben@example.net")
            && !taken[0].0.contains("dan@")
            && taken[1].0.contains("dan@example.com")
            && !taken[1].0.contains("ben@"),
        "{taken:?}"
    );
    for (_, data) in &taken {
        assert!(
            data.contains("BEGIN PGP MESSAGE") && !data.contains(SECRET) && !data.contains(SUBJECT) && !data.contains("dan@example.com"),
            "{data}"
        );
    }
    // Ada finds everything again in the draft and in Sent.
    let reopened = ada.opens(&draft, ADA);
    let view = view_of(&reopened);
    assert_eq!((view.subject.as_str(), view.bcc.as_str(), view.to.as_str()), (SUBJECT, "dan@example.com", BEN));
    assert!(view.html.unwrap().contains(SECRET));
    assert_eq!(view_of(&ada.opens(&sealed.own, ADA)).bcc, "dan@example.com");
    // Ben sees no trace of Dan.
    let at_ben = ben.opens(&sealed.copies[0].bytes, ADA);
    let all = format!("{:?}{}", view_of(&at_ben), String::from_utf8_lossy(at_ben.shown.as_ref().unwrap().parts[0].bytes.expose()));
    assert!(all.contains(SECRET) && !all.contains("dan@"));
    assert_eq!(bar_of(&at_ben).seal, Signed::Signed { address: "ada@example.org".into(), verified: false });
}

#[test]
fn a_draft_without_a_key_is_not_written() {
    assert_eq!(crate::ui_crypt::Keep::Nowhere.bytes(b"x".to_vec(), NOW), Err(Error::KeyMissing));
    assert_eq!(crate::ui_crypt::Keep::Plain.bytes(b"x".to_vec(), NOW), Ok(b"x".to_vec()));
}

#[test]
fn attachments_come_out_of_the_opened_message() {
    let (ada, ben) = friends("crypt-files");
    let mut letter = mail(ADA, BEN);
    letter.attachments = vec![send::Attachment { file_name: "plan.txt".into(), mime_type: "text/plain".into(), bytes: b"dig here".to_vec() }];
    let sealed = seal(&ada.order(&letter, false, true), &letter, NOW).unwrap();
    assert!(message::attachment_parts(&sealed.copies[0].bytes).iter().all(|a| a.name != "plan.txt"));
    let opened = ben.opens(&sealed.copies[0].bytes, ADA);
    let view = view_of(&opened);
    assert_eq!(view.attachments.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["plan.txt"]);
    let shown = opened.shown.unwrap();
    let (bytes, index) = shown.attachment(0).unwrap();
    assert_eq!(message::attachment_parts(bytes.expose())[index].bytes, b"dig here");
    assert!(shown.attachment(1).is_none());
}

#[test]
fn a_signed_mail_is_shown_as_usual_with_a_bar() {
    let (ada, ben) = friends("crypt-signed");
    let letter = mail(ADA, BEN);
    let signed = seal(&ada.order(&letter, true, false), &letter, NOW).unwrap();
    let opened = ben.opens(&signed.copies[0].bytes, ADA);
    let shown = opened.shown.as_ref().unwrap();
    assert!(shown.is_usual() && shown.rules.keep_text);
    assert_eq!(bar_of(&opened).seal, Signed::Signed { address: "ada@example.org".into(), verified: false });
    assert!(view_of(&opened).html.unwrap().contains(SECRET));
    // Ben compares the fingerprint.
    ben.does(&KeyWork::Verify { address: "ada@example.org".into(), fingerprint: ada.own().fingerprint, on: true }).unwrap();
    assert_eq!(bar_of(&ben.opens(&signed.copies[0].bytes, ADA)).seal, Signed::Signed { address: "ada@example.org".into(), verified: true });
}

#[test]
fn a_changed_key_waits_and_stops_the_sending() {
    let (ada, ben) = friends("crypt-changed");
    let new_ada = Person::with_key("crypt-changed-ada2", ADA);
    let hello = mail(ADA, BEN);
    let from_new = seal(&new_ada.order(&hello, true, false), &hello, NOW).unwrap();
    let opened = ben.opens(&from_new.copies[0].bytes, ADA);
    assert_eq!(opened.offer, Some(Offer::Changed));
    assert_eq!(bar_of(&opened).seal, Signed::KeyChanged { address: "ada@example.org".into(), key: new_ada.own().fingerprint });
    let (_, missing) = parties(&ben.known(), &[ADA.to_string()], NOW);
    assert_eq!(missing, Missing { changed: vec!["ada@example.org".into()], ..Missing::default() });
    // Another key than the one that waits is not decided about.
    ben.does(&KeyWork::Decide { address: "ada@example.org".into(), seen: ada.own().fingerprint, take: true }).unwrap();
    assert!(ben.known().book.contact("ada@example.org").unwrap().changed.is_some());
    ben.does(&KeyWork::Decide { address: "ada@example.org".into(), seen: new_ada.own().fingerprint, take: false }).unwrap();
    let (parties, missing) = parties(&ben.known(), &[ADA.to_string()], NOW);
    assert!(missing.is_empty());
    assert_eq!(parties[0].cert.as_ref().unwrap().fingerprint, ada.own().fingerprint);
}

#[test]
fn a_recovery_file_brings_the_key_to_another_computer() {
    let (ada, ben) = friends("crypt-recovery");
    let letter = mail(BEN, ADA);
    let sealed = seal(&ben.order(&letter, true, true), &letter, NOW).unwrap();
    let fingerprint = ada.own().fingerprint;
    let Ok(KeyDone::Recovery { key, file, code }) = ada.does(&KeyWork::Recovery(fingerprint.clone())) else { panic!() };
    assert_eq!(key, fingerprint);
    assert!(!ada.known().own[0].saved, "the file is made and not saved yet: the page still says that there is none");
    ada.does(&KeyWork::Saved(key)).unwrap();
    assert!(ada.known().own[0].saved);
    assert!(code.with(|text| ada.files_with(text)).is_empty());
    let elsewhere = Person::new("crypt-recovery-new", ADA);
    assert_eq!(
        bar_of(&elsewhere.opens(&sealed.copies[0].bytes, BEN)).lock,
        Lock::Closed(read::Closed::NoKey(vec![ada.own().encryption_ids[0], ben.own().encryption_ids[0]]))
    );
    let import = |passphrase: Option<&str>, mine: bool| {
        elsewhere.does(&KeyWork::Import { file: file.clone().into_bytes(), passphrase: passphrase.map(|p| Arc::new(SecretText::new(p))), mine })
    };
    assert!(matches!(import(None, false), Err(Error::WrongPassphrase)));
    assert!(matches!(import(Some("wrong"), true), Err(Error::WrongPassphrase)));
    // A secret key from a file may be one that somebody else holds too: the person is asked.
    assert!(matches!(import(Some(&code.with(str::to_string)), false), Ok(KeyDone::IsItMine(named)) if named[0].fingerprint == fingerprint));
    assert!(elsewhere.known().own.is_empty());
    assert!(matches!(import(Some(&code.with(str::to_string)), true), Ok(KeyDone::Imported { own: 1, .. })));
    assert!(matches!(import(Some(&code.with(str::to_string)), false), Ok(KeyDone::Imported { own: 1, .. })), "it is among the own ones");
    assert!(view_of(&elsewhere.opens(&sealed.copies[0].bytes, BEN)).text.contains(SECRET));
    // Deleted, it opens nothing any more.
    elsewhere.does(&KeyWork::DeleteOwn(fingerprint)).unwrap();
    assert!(elsewhere.opens(&sealed.copies[0].bytes, BEN).shown.unwrap().parts.is_empty());
}

#[test]
fn a_book_that_cannot_be_read_is_not_written_over() {
    let ada = Person::with_key("crypt-book-ada", ADA);
    let store = MailStore::new(account::account_dir(&ada.desk.root, &ada.desk.account_id));
    let newer = br#"{"format":"azmail.keys","version":9}"#;
    store.put(BOOK, newer).unwrap();
    assert_eq!(ada.known().problem, Some(Error::Refused("key-book-version")));
    let hello = mail(BEN, ADA);
    let ben = Person::with_key("crypt-book-ben", BEN);
    let bytes = seal(&ben.order(&hello, false, false), &hello, NOW).unwrap().copies[0].bytes.clone();
    ada.opens(&bytes, BEN);
    assert!(ada.does(&KeyWork::Remove { address: "x@y.org".into() }).is_err());
    assert_eq!(store.get(BOOK).unwrap(), newer);
}

#[test]
fn the_real_subject_is_only_in_memory() {
    let entry = |path: &str, id: &str| crate::store::IndexEntry { path: path.into(), message_id: id.into(), subject: "...".into(), ..Default::default() };
    let mail = entry("mail/inbox/2026/09/1.eml", "1@x");
    let mut crypt = Crypt::default();
    assert_eq!(crypt.subject("ada", &mail), "...");
    crypt.remember_subject("ada", &mail, SUBJECT);
    assert_eq!(crypt.subject("ada", &mail), SUBJECT);
    // Another mail that copied the Message-ID, one that got the old number, and the same number in another account.
    assert_eq!(crypt.subject("ada", &entry("mail/inbox/2026/09/2.eml", "1@x")), "...");
    assert_eq!(crypt.subject("ada", &entry("mail/inbox/2026/09/1.eml", "2@x")), "...");
    assert_eq!(crypt.subject("ben", &mail), "...");
}

/// The sender as the window shows it: read by the reader that shows the message.
fn shown_sender(raw: &[u8]) -> String {
    message::parse_view(raw).unwrap().from
}

/// A stranger writes the boss's address into From, puts a key of his own into the mail and signs with it.
#[test]
fn a_forged_first_mail_is_never_green() {
    let _words = crate::l10n::in_english();
    let ada = Person::with_key("crypt-forged-ada", ADA);
    let (mallory, boss) = (Person::with_key("crypt-forged-mallory", BEN), Person::with_key("crypt-forged-boss", BEN));
    let signed_by = |person: &Person| {
        let letter = mail(BEN, ADA);
        seal(&person.order(&letter, true, false), &letter, NOW).unwrap().copies[0].bytes.clone()
    };
    let said = |raw: &[u8]| crate::ui_crypt::lines(&bar_of(&ada.opens(raw, BEN)));
    let forged = said(&signed_by(&mallory));
    assert_eq!(forged.len(), 1);
    assert_eq!((forged[0].tone, forged[0].text.as_str()), (Tone::Plain, "Signed. Key of ben@example.net not verified"));
    // The real one afterwards is a warning, and green for nobody until Ada has compared a fingerprint.
    let real = signed_by(&boss);
    assert!(said(&real).iter().all(|line| line.tone == Tone::Warning));
    ada.does(&KeyWork::Decide { address: "ben@example.net".into(), seen: boss.own().fingerprint, take: true }).unwrap();
    assert_eq!(said(&real)[0].tone, Tone::Plain);
    ada.does(&KeyWork::Verify { address: "ben@example.net".into(), fingerprint: boss.own().fingerprint, on: true }).unwrap();
    assert_eq!((said(&real)[0].tone, said(&real)[0].text.as_str()), (Tone::Good, "Signed by ben@example.net, verified"));
    // The key that Ada turned down is nobody's any more: the mail says nothing about who wrote it.
    let turned_down = said(&signed_by(&mallory));
    assert_eq!((turned_down.len(), turned_down[0].tone, turned_down[0].text.as_str()), (1, Tone::Plain, "Unknown key"));
}

/// `Fr om:` is a sender for the reader that shows the message and nothing for the one that looks for keys.
#[test]
fn a_mail_teaches_no_key_of_somebody_it_is_not_shown_from() {
    let (ada, mallory) = (Person::with_key("crypt-planted-ada", ADA), Person::with_key("crypt-planted-mallory", BEN));
    let hello = mail(BEN, ADA);
    let honest = seal(&mallory.order(&hello, false, false), &hello, NOW).unwrap().copies[0].bytes.clone();
    let raw = String::from_utf8(honest.clone()).unwrap().replacen("\r\nTo: ", "\r\nFr om: Shop <news@shop.example>\r\nTo: ", 1).into_bytes();
    assert_eq!(shown_sender(&raw), "", "programs read two senders");
    let opened = ada.opens(&raw, &shown_sender(&raw));
    assert_eq!((opened.offer, ada.known().book.contacts().filter(|(_, c)| c.key.is_some()).count()), (None, 0));
    // The same mail without the trick teaches it.
    assert_eq!(ada.opens(&honest, &shown_sender(&honest)).offer, Some(Offer::First));
}

/// Fields around a signed part do not change how the signed text is read.
#[test]
fn nothing_outside_changes_or_hides_a_signed_text() {
    let (ada, ben) = friends("crypt-outside");
    let mut letter = mail(ADA, BEN);
    (letter.text_body, letter.html_body) = ("Pay 10 =\n000 to Ben\n".into(), None);
    let raw = String::from_utf8(seal(&ada.order(&letter, true, false), &letter, NOW).unwrap().copies[0].bytes.clone()).unwrap();
    let shown = |raw: &str| {
        let opened = ben.opens(raw.as_bytes(), ADA);
        assert!(matches!(bar_of(&opened).seal, Signed::Signed { .. }));
        let view = view_of(&opened);
        (view.text, view.html, view.attachments.len())
    };
    let honest = shown(&raw);
    assert!(honest.0.contains("Pay 10 =") && honest.2 == 0, "{honest:?}");
    for field in [
        "Con tent-Transfer-Encoding: quoted-printable",
        "\u{c}Content-Transfer-Encoding: quoted-printable",
        "Con tent-Type: text/html",
        "Con tent-Disposition: attachment; filename=a.txt",
        "\u{c}Content-Disposition: attachment; filename=a.txt",
        "X: =?utf-8?B?",
        "X: \"",
        "X\0: a\r\nCon\0tent-Type: text/html",
    ] {
        assert_eq!(shown(&format!("{field}\r\n{raw}")), honest, "{field:?}");
    }
}

/// A draft or a mail of the Outbox that does not open is not edited: an empty window over it would replace it.
#[test]
fn a_draft_that_stays_closed_opens_no_window() {
    let _words = crate::l10n::in_english();
    let ada = Person::with_key("crypt-draft-ada", ADA);
    let keep = crate::ui_crypt::Keep::Sealed(Box::new(ada.own()));
    let draft = keep.bytes(crate::compose::draft_bytes(&mail(ADA, BEN), NOW), NOW).unwrap();
    // The keyring has lost the key, or the person said no to it.
    let lost = Person { dir: TempDir::new("crypt-draft-lost"), desk: Desk { ring: Arc::new(MemoryKeyring::new()), ..ada.desk.clone() }, from: ADA };
    let shown = lost.opens(&draft, ADA).shown.unwrap();
    for kind in [ComposeKind::Draft, ComposeKind::Again] {
        let Hold::Closed(why) = hold(&shown, kind) else { panic!("{kind:?} opens over a message that is closed") };
        assert!(!why.is_empty() && !why.contains("azmail-"), "{why}");
    }
    assert_eq!((hold(&shown, ComposeKind::New), hold(&shown, ComposeKind::Reply)), (Hold::Go, Hold::Go));
    // Being opened, or only scrolled past: the window waits for the text.
    for busy in [true, false] {
        let shown = closed(&draft, busy).unwrap();
        for kind in [ComposeKind::Draft, ComposeKind::Again, ComposeKind::Reply] {
            assert_eq!(hold(&shown, kind), Hold::Open, "{kind:?} {busy}");
        }
    }
    // With its key it opens, whole.
    let opened = ada.opens(&draft, ADA);
    assert_eq!(hold(opened.shown.as_ref().unwrap(), ComposeKind::Draft), Hold::Go);
    assert!(view_of(&opened).text.contains(SECRET));
    // A signed message that nobody encrypted, and a message of two texts of which only one could be quoted.
    let (ben, letter) = (Person::with_key("crypt-draft-ben", BEN), mail(BEN, ADA));
    let signed = seal(&ben.order(&letter, true, false), &letter, NOW).unwrap().copies[0].bytes.clone();
    assert_eq!(hold(&ada.opens(&signed, BEN).shown.unwrap(), ComposeKind::Draft), Hold::Go);
    let mixed = [&b"From: Ada <ada@example.org>\r\nContent-Type: multipart/mixed; boundary=m\r\n\r\n--m\r\nContent-Type: text/plain\r\n\r\nin front\r\n--m\r\n"[..], draft.split(|b| *b == b'\n').skip_while(|l| !l.starts_with(b"Content-Type")).collect::<Vec<_>>().join(&b'\n').as_slice(), b"\r\n--m--\r\n"].concat();
    let mixed = ada.opens(&mixed, ADA).shown.unwrap();
    assert!(mixed.parts.len() == 2, "{}", mixed.parts.len());
    assert!(matches!(hold(&mixed, ComposeKind::Draft), Hold::Closed(_)));
}

#[test]
fn a_signature_does_not_take_the_warning_about_the_sender_away() {
    let (ada, eve) = (Person::with_key("crypt-doubt-ada", ADA), Person::with_key("crypt-doubt-eve", "Eve <eve@evil.example>"));
    let letter = mail("Eve <eve@evil.example>", ADA);
    for (sign, encrypt) in [(true, false), (false, true)] {
        let _ = eve.does(&KeyWork::Import { file: public_file(&ada.own()).into_bytes(), passphrase: None, mine: false });
        let sealed = seal(&eve.order(&letter, sign, encrypt), &letter, NOW).unwrap();
        let raw = String::from_utf8(sealed.copies[0].bytes.clone()).unwrap();
        for more in ["no colon here\r\n", "Fr om: Ben <ben@example.net>\r\n", "X: a\rFrom: ben@example.net\r\n"] {
            let forged = format!("{more}{raw}").replacen("From: Eve <eve@evil.example>", &format!("From: {BEN}"), 1);
            let outside = message::parse_view(forged.as_bytes()).unwrap();
            assert!(outside.from.is_empty() && matches!(outside.doubt, Some(message::Doubt::Sender(_))), "{more:?}: {outside:?}");
            let shown = ada.opens(forged.as_bytes(), &outside.from).shown.unwrap();
            let view = shown.main_view(Some(&outside)).unwrap();
            assert_eq!((view.from.as_str(), &view.doubt), ("", &outside.doubt), "{more:?}");
            // An encrypted text that names another sender inside than outside is not handed to an answer.
            assert_eq!(view.text.contains(SECRET), sign, "{more:?}");
        }
        // An honest one keeps its sender.
        let outside = message::parse_view(raw.as_bytes()).unwrap();
        let view = ada.opens(raw.as_bytes(), &outside.from).shown.unwrap().main_view(Some(&outside)).unwrap();
        assert_eq!((view.from.as_str(), view.doubt), ("Eve <eve@evil.example>", None));
    }
}

#[test]
fn a_file_with_several_addresses_changes_nothing_before_the_person_chose() {
    let ada = Person::with_key("crypt-choose-ada", ADA);
    let (ben, cy) = (Person::with_key("crypt-choose-ben", BEN).own(), Person::with_key("crypt-choose-cy", "Cy <cy@example.com>").own());
    let file = armor::write(Kind::PublicKey, &[ben.data.clone(), cy.data.clone()].concat()).into_bytes();
    let Ok(KeyDone::Choose(named)) = ada.does(&KeyWork::Import { file: file.clone(), passphrase: None, mine: false }) else { panic!("no question") };
    let one = |address: &str, cert: &Cert| Named { address: address.into(), fingerprint: cert.fingerprint.clone() };
    assert_eq!(named, [one("ben@example.net", &ben), one("cy@example.com", &cy)]);
    assert_eq!(ada.known().book, KeyBook::default());
    let add = |chosen: Vec<Named>| ada.does(&KeyWork::Add { file: file.clone(), chosen });
    // An address the key does not name, and a key that is not in the file.
    assert!(add(vec![one("cy@example.com", &ben)]).is_err());
    assert!(add(vec![one("ada@example.org", &ada.own())]).is_err());
    assert_eq!(ada.known().book, KeyBook::default());
    assert!(matches!(add(vec![named[1].clone()]), Ok(KeyDone::Imported { own: 0, contacts, .. }) if contacts == ["cy@example.com"]));
    let known = ada.known();
    assert_eq!(known.book.contacts().map(|(address, _)| address).collect::<Vec<_>>(), ["cy@example.com"]);
    assert!(matches!(add(named), Ok(KeyDone::Imported { own: 0, contacts, .. }) if contacts == ["ben@example.net", "cy@example.com"]));
}

#[test]
fn after_a_revoked_or_expired_key_comes_a_new_one_and_old_mail_still_opens() {
    // Taken back now, or at its end a little later.
    for (ends, then) in [(KeyWork::Revoke as fn(Fingerprint) -> KeyWork, NOW), (|key| KeyWork::Expiry(key, Some(NOW + 10)), NOW + 20)] {
        let (ada, ben) = friends("crypt-again");
        let in_use = || ada.known().own_for("ada@example.org", then).map(|own| own.cert.fingerprint.clone());
        let old = in_use().unwrap();
        let letter = mail(BEN, ADA);
        let sealed = seal(&ben.order(&letter, true, true), &letter, NOW).unwrap().copies[0].bytes.clone();
        ada.does(&ends(old.clone())).unwrap();
        assert_eq!(in_use(), None);
        ada.does(&KeyWork::Create { user_id: ADA.into() }).unwrap();
        assert!(in_use().is_some_and(|new| new != old) && ada.known().own.len() == 2);
        assert!(view_of(&ada.opens(&sealed, BEN)).text.contains(SECRET), "a message to the old key");
        if then == NOW {
            let answer = mail(ADA, BEN);
            let sent = seal(&ada.order(&answer, true, true), &answer, NOW).unwrap();
            assert!(view_of(&ada.opens(&sent.own, ADA)).text.contains(SECRET), "with the new key");
        }
    }
}

#[test]
fn a_key_of_somebody_else_is_taken_only_from_a_sender_whose_key_was_compared() {
    let cy = Person::with_key("crypt-gossip-cy", "Cy <cy@example.com>");
    let bring = |to: &Person, from: &Person, sign: bool| {
        let _ = from.does(&KeyWork::Import { file: public_file(&cy.own()).into_bytes(), passphrase: None, mine: false });
        let _ = from.does(&KeyWork::Import { file: public_file(&to.own()).into_bytes(), passphrase: None, mine: false });
        let mut letter = mail(from.from, to.from);
        letter.cc = vec!["cy@example.com".into()];
        let sealed = seal(&from.order(&letter, sign, true), &letter, NOW).unwrap();
        let opened = to.opens(&sealed.copies[0].bytes, from.from);
        assert!(view_of(&opened).text.contains(SECRET));
        to.known().book.contact("cy@example.com").is_some()
    };
    let (ada, ben) = friends("crypt-gossip");
    assert!(!bring(&ben, &ada, false), "nobody signed it");
    assert!(!bring(&ben, &ada, true), "known, but anybody can bring a key in one mail and use it in the next");
    let ada_key = ada.own().fingerprint;
    ben.does(&KeyWork::Verify { address: "ada@example.org".into(), fingerprint: ada_key, on: true }).unwrap();
    assert!(!bring(&ben, &ada, false), "still nobody signed it");
    assert!(bring(&ben, &ada, true), "the key fills the gap");
    let (dan, eve) = (Person::with_key("crypt-gossip-dan", "Dan <dan@example.com>"), Person::with_key("crypt-gossip-eve", "Eve <eve@evil.example>"));
    assert!(!bring(&dan, &eve, true), "a stranger brings his own key and signs with it");
}

/// Two that change the files at once: every contact either of them adds is there in the end.
#[test]
fn two_that_change_the_key_files_at_once_lose_nothing() {
    let ada = Person::new("crypt-two", ADA);
    let certs: Vec<(String, Cert)> = (0..8)
        .map(|n| {
            let address = format!("friend{n}@example.net");
            let key = ENGINE.create(&NewKey { user_id: address.clone(), created: NOW, expires: None }, &mut OsRng).unwrap();
            (address, key.cert)
        })
        .collect();
    std::thread::scope(|scope| {
        for half in certs.chunks(4) {
            let desk = ada.desk.clone();
            scope.spawn(move || {
                for (address, cert) in half {
                    desk.change(|book| book.offer(address, cert, Source::Import, NOW, &ENGINE, &Limits::default())).unwrap();
                }
            });
        }
    });
    assert_eq!(ada.known().book.contacts().count(), certs.len());
}

/// The files `crypt_old_files/` were written by the AzMail of 22 December 2026 (master b142c571c9): an own key with a
/// recovery file, Ben with a compared key, Cy with a key, one turned down and one that waits; the entry of the keyring.
#[test]
fn the_key_files_of_an_earlier_azmail_are_read_and_go_on() {
    const FILES: [(&str, &[u8]); 3] = [
        ("contacts.json", include_bytes!("crypt_old_files/contacts.json")),
        ("own.json", include_bytes!("crypt_old_files/own.json")),
        ("E3FEE1E262C3A0D8C0EC4EC7D10E0BB405BF4BED.key", include_bytes!("crypt_old_files/E3FEE1E262C3A0D8C0EC4EC7D10E0BB405BF4BED.key")),
    ];
    // The keyring entries are named after the account.
    let ada = Person::new("old", ADA);
    let store = MailStore::new(account::account_dir(&ada.desk.root, &ada.desk.account_id));
    for (name, bytes) in FILES {
        store.put(&format!("{FOLDER}/{name}"), bytes).unwrap();
    }
    let mut entry = include_str!("crypt_old_files/ring.txt").lines();
    ada.desk.ring.set(entry.next().unwrap(), entry.next().unwrap()).unwrap();
    let as_it_was = |known: &Known| {
        assert_eq!(known.problem, None);
        let ben = known.book.contact("ben@example.net").unwrap().key.clone().unwrap();
        assert_eq!((ben.verified, ben.source), (Some(NOW + 5), Source::Autocrypt));
        let cy = known.book.contact("cy@example.com").unwrap();
        assert_eq!((cy.key.as_ref().unwrap().source, cy.changed.is_some(), cy.refused.len()), (Source::Wkd, true, 1));
        assert!(known.own.len() == 1 && known.own[0].saved);
    };
    as_it_was(&ada.known());
    // Reading changes nothing; a new contact and a message to the old key do not disturb what is there.
    assert_eq!(store.get(BOOK).unwrap(), FILES[0].1);
    let dan = Person::with_key("old-dan", "Dan <dan@example.com>");
    dan.does(&KeyWork::Import { file: public_file(&ada.own()).into_bytes(), passphrase: None, mine: false }).unwrap();
    let letter = mail("Dan <dan@example.com>", ADA);
    let sealed = seal(&dan.order(&letter, true, true), &letter, NOW).unwrap().copies[0].bytes.clone();
    assert!(view_of(&ada.opens(&sealed, "Dan <dan@example.com>")).text.contains(SECRET));
    let known = ada.known();
    as_it_was(&known);
    assert_eq!(known.book.contacts().count(), 3);
}

/// Killed in the middle of its writes, again and again: the files are a whole old or a whole new state each time.
#[cfg(unix)]
#[test]
fn a_write_that_is_broken_off_leaves_whole_files() {
    const FOLDER_OF_THE_CHILD: &str = "AZMAIL_TEST_KEY_WRITER";
    if let Some(folder) = std::env::var_os(FOLDER_OF_THE_CHILD) {
        // The child: a contact goes and comes, an own key gets a new end, until somebody ends it.
        let desk = Desk { root: DriveFolder::outside(std::path::PathBuf::from(folder)), account_id: "killed".into(), ring: Arc::new(MemoryKeyring::new()) };
        let own = |n: i64| KeyWork::Expiry(load(&desk.root, "killed").own[0].cert.fingerprint.clone(), Some(NOW + n));
        work(&desk, "ada@example.org", &KeyWork::Create { user_id: ADA.into() }, NOW, &mut Nobody).0.unwrap();
        let ben = ENGINE.create(&NewKey { user_id: BEN.into(), created: NOW, expires: None }, &mut OsRng).unwrap().cert;
        for n in 1000.. {
            desk.change(|book| book.offer("ben@example.net", &ben, Source::Import, NOW, &ENGINE, &Limits::default())).unwrap();
            if n == 1000 {
                println!("written");
            }
            work(&desk, "ada@example.org", &own(n), NOW, &mut Nobody).0.unwrap();
            desk.change(|book| Ok(book.remove("ben@example.net"))).unwrap();
        }
        return;
    }
    let mut states = std::collections::BTreeSet::new();
    for round in 0..24u64 {
        let dir = TempDir::new("crypt-killed");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "crypt::crypt_test::a_write_that_is_broken_off_leaves_whole_files", "--nocapture"])
            .env(FOLDER_OF_THE_CHILD, &dir.0)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let first = BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok).find(|line| line.contains("written"));
        assert!(first.is_some(), "the child wrote");
        std::thread::sleep(std::time::Duration::from_micros(round * 700));
        child.kill().unwrap();
        child.wait().unwrap();
        let known = load(&dir.folder(), "killed");
        assert!(known.problem.is_none() && known.own.len() == 1, "round {round}: {:?}", known.problem);
        states.insert(known.book.contacts().count());
        // The lock of the one that is gone holds nobody up.
        let desk = Desk { root: dir.folder(), account_id: "killed".into(), ring: Arc::new(MemoryKeyring::new()) };
        desk.change(|book| Ok(book.remove("ben@example.net"))).unwrap();
    }
    assert!(states.iter().all(|count| *count <= 1), "{states:?}");
}

/// Somebody who took an encrypted mail on its way sends it on, with the sender's name and address lines of his own. The
/// person sees the true signature and answers with the text: it goes to the sender and to nobody else.
#[test]
fn an_answer_to_a_mail_that_was_sent_on_goes_to_its_sender_alone() {
    let (ada, ben) = friends("crypt-sent-on");
    let letter = mail(BEN, ADA);
    let stolen = seal(&ben.order(&letter, true, true), &letter, NOW).unwrap().copies[0].bytes.clone();
    let own_lines = b"Reply-To: \"Ben\" <ben@evil.example>\r\nCc: eve@evil.example\r\n";
    let opened = ada.opens(&[&own_lines[..], &stolen].concat(), BEN);
    let outside = message::parse_view(&[&own_lines[..], &stolen].concat()).unwrap();
    let shown = opened.shown.as_ref().unwrap();
    assert_eq!((shown.rules.quote, shown.only_outside.as_slice()), (Quote::All, &["reply-to", "cc"][..]));
    let view = shown.main_view(Some(&outside)).unwrap();
    assert!(view.text.contains(SECRET) && view.reply_to.contains("evil") && view.cc.contains("evil"), "the pane shows what came");
    for kind in [ComposeKind::Reply, ComposeKind::ReplyAll] {
        let start = crate::ui_crypt::to_answer(&view, "...", Some(shown), kind);
        let fields = crate::compose::reply_fields(&start, "ada@example.org", kind == ComposeKind::ReplyAll);
        assert_eq!((address::single(&fields.to), fields.cc.as_str()), (Some(ben.address()), ""), "{kind:?}");
    }
    // The person's own draft that somebody filed back with a line of his own: he is not among the recipients.
    let draft = mail(ADA, BEN);
    let kept = kept(&ada.own(), &crate::send::build_message(&draft, NOW).bytes, NOW).unwrap();
    let opened = ada.opens(&[&b"Bcc: \"Ben\" <ben@evil.example>\r\n"[..], &kept].concat(), ADA);
    let shown = opened.shown.as_ref().unwrap();
    assert_eq!(shown.only_outside, ["bcc"]);
    let start = crate::ui_crypt::to_answer(&shown.main_view(None).unwrap(), "...", Some(shown), ComposeKind::Draft);
    assert_eq!((address::single(&start.to), start.bcc.as_str()), (Some(ben.address()), ""));
    // The true one: its own lines stand inside, and nobody is left out.
    let mut letter = mail(BEN, ADA);
    letter.cc = vec!["Cy <cy@example.com>".into()];
    let cy = Person::with_key("crypt-sent-on-cy", "Cy <cy@example.com>");
    ben.does(&KeyWork::Import { file: public_file(&cy.own()).into_bytes(), passphrase: None, mine: false }).unwrap();
    let real = seal(&ben.order(&letter, true, true), &letter, NOW).unwrap().copies[0].bytes.clone();
    let opened = ada.opens(&real, BEN);
    let shown = opened.shown.as_ref().unwrap();
    assert!(shown.only_outside.is_empty(), "{:?}", shown.only_outside);
    let view = shown.main_view(Some(&message::parse_view(&real).unwrap())).unwrap();
    assert!(crate::compose::reply_fields(&crate::ui_crypt::to_answer(&view, "...", Some(shown), ComposeKind::ReplyAll), "ada@example.org", true).cc.contains("cy@example.com"));
}
