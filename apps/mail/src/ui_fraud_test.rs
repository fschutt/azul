//! The sentences, the questions and the links of a mail that is a fraud.

use super::*;

fn say(warning: &Warning) -> (String, String) {
    let _words = crate::l10n::in_english();
    let english = sentence(warning);
    let _language = azul_appkit::l10n::set_locale("de-DE");
    let german = sentence(warning);
    let _language = azul_appkit::l10n::set_locale("en-US");
    (english, german)
}

#[test]
fn a_sentence_names_what_is_wrong_and_what_is_real() {
    let text = |s: &str| s.to_string();
    for (warning, names) in [
        (Warning::LooksLike { name: text("paypa1.test"), real: text("paypal.com") }, &["paypa1.test", "paypal.com"][..]),
        (Warning::NotOf { name: text("paypal-login.test"), company: "PayPal" }, &["paypal-login.test", "PayPal"]),
        (Warning::Claims { company: text("PayPal"), name: text("mailer.example") }, &["PayPal", "mailer.example"]),
        (Warning::OtherAddress { shown: text("a@x.example"), name: text("b@y.example") }, &["a@x.example", "b@y.example"]),
        (Warning::Stranger { person: text("Anna"), address: text("b@y.example") }, &["Anna", "b@y.example"]),
        (Warning::ReplyLooksLike { name: text("x1.example"), real: text("xl.example") }, &["x1.example", "xl.example"]),
        (Warning::LinkLooksLike { name: text("x1.example"), real: text("xl.example") }, &["x1.example", "xl.example"]),
        (Warning::LinkHides { shown: text("www.x.example"), name: text("y.example") }, &["www.x.example", "y.example"]),
        (Warning::Program { file: text("a.pdf.exe") }, &["a.pdf.exe"]),
        (Warning::NewAccount, &[]),
    ] {
        let (english, german) = say(&warning);
        assert_ne!(english, german);
        for sentence in [&english, &german] {
            assert!(!sentence.contains("azmail-") && !sentence.contains('{'), "{sentence}");
            for name in names {
                assert!(sentence.contains(name), "{name} in {sentence}");
            }
        }
    }
}

#[test]
fn only_what_is_about_the_sender_can_be_taken_back() {
    let text = String::from("x");
    assert_eq!(answer_to(&Warning::Claims { company: text.clone(), name: text.clone() }).map(|a| a.1), Some(Action::FraudHonest));
    assert_eq!(answer_to(&Warning::NewAccount).map(|a| a.1), Some(Action::FraudAccountRight));
    assert_eq!(answer_to(&Warning::LinkHides { shown: text.clone(), name: text.clone() }), None);
    assert_eq!(answer_to(&Warning::Program { file: text }), None);
}

#[test]
fn the_question_shows_the_real_target_and_the_whole_address() {
    let _words = crate::l10n::in_english();
    let href = "https://www.example.com@evil.example/konto?a=1";
    let (title, detail) = link_question(href, &Question::OtherTarget { shown: "www.example.com".into(), target: "evil.example".into() });
    assert_eq!(title, "Open evil.example?");
    assert!(detail.contains("www.example.com") && detail.ends_with(href), "{detail}");
    let long = format!("https://evil.example/{}", "a".repeat(5000));
    let (_, detail) = link_question(&long, &Question::Suspicious { target: "evil.example".into() });
    assert!(detail.chars().count() < 400 && detail.ends_with('…'), "{detail}");
    // a foreign letter is shown in the form of the network too
    let (title, _) = link_question("https://pаypal.example/", &Question::No);
    assert!(title.contains("xn--pypal-4ve.example"), "{title}");
    // what turns the writing around stands in no title
    let (title, _) = file_text(&crate::phish::shown_file("Rechnung\u{202E}fdp.exe"), FileSign::Program, FileWish::Open);
    assert!(!title.contains('\u{202E}') && title.contains(".exe"), "{title}");
}

fn count(dom: &Dom, found: &mut Vec<(String, Option<String>)>) {
    if let Some(href) = dom.root.get_attribute(AzString::from("href")).into_option() {
        let title = dom.root.get_attribute(AzString::from("title")).into_option().map(|t| t.as_str().to_string());
        found.push((href.as_str().to_string(), title));
    }
    for child in dom.children.as_ref() {
        count(child, found);
    }
}

#[test]
fn every_link_of_a_page_says_where_it_goes() {
    let page = crate::html::sanitize_mail(
        "<p><a href=\"https://t.example/1\">www.shop.example</a> <b><a href='mailto:ada@example.org'>Ada</a></b></p><a href='javascript:alert(1)'>x</a><a href='https://a b/'>y</a>",
        &crate::html::PictureOptions { web: false, inline: Vec::new(), sheets: Vec::new() },
    );
    let xml = azul::xml::Xml::from_str(page.xhtml.as_str());
    let ResultXmlXmlError::Ok(xml) = xml else { panic!("the page is no XML") };
    let app = RefAny::new(());
    let body = with_links(Dom::create_from_parsed_xml(xml), &[page.xhtml.as_str()], &app);
    let mut links = Vec::new();
    count(&body, &mut links);
    assert_eq!(links[0], ("https://t.example/1".to_string(), Some("t.example".to_string())));
    assert_eq!(links[1], ("mailto:ada@example.org".to_string(), Some("mailto:ada@example.org".to_string())));
    assert!(links[2..].iter().all(|(_, title)| title.is_none()), "nothing opens these: {links:?}");
}

#[test]
fn each_link_keeps_its_own_text() {
    let page = |body: &str| {
        let page = crate::html::sanitize_mail(body, &crate::html::PictureOptions { web: false, inline: Vec::new(), sheets: Vec::new() });
        let ResultXmlXmlError::Ok(xml) = azul::xml::Xml::from_str(page.xhtml.as_str()) else { panic!("the page is no XML") };
        let mut hrefs = Vec::new();
        count(&Dom::create_from_parsed_xml(xml), &mut hrefs);
        let links = html::read(page.xhtml.as_str()).links;
        let mut at = 0;
        hrefs.into_iter().map(|(href, _)| (text_of(&links, &mut at, &href), href)).collect::<Vec<_>>()
    };
    let last = |body: &str| page(&format!("{body}<p><a href=\"https://b.example/end\">www.shop.example</a></p>")).pop();
    let wanted = Some(("www.shop.example".to_string(), "https://b.example/end".to_string()));
    // before it: a picture's areas, a link in a link, an empty one, one without an address, more than anybody wrote by hand
    for before in [
        "<map><area href=\"https://a.example/1\"/></map>".to_string(),
        "<a href=\"https://a.example/1\">x<a href=\"https://a.example/2\">y</a>z</a>".to_string(),
        "<a href=\"https://a.example/1\"></a><a name=\"x\">y</a><a href=\"\">z</a>".to_string(),
        "<a href=\"https://a.example/?a=1&amp;b=2\">&lt;x&gt;</a>".to_string(),
        "<a href=\"https://a.example/1\">x</a>".repeat(700),
    ] {
        assert_eq!(last(&before), wanted, "{}", before.chars().take(80).collect::<String>());
    }
}

/// An account with these mails in its Inbox, the first one open.
fn opened(dir: &crate::testutil::TempDir, mails: &[&str]) -> MailApp {
    use crate::testutil::MailFolder;
    let account = Account { id: "me@musterbau.example".into(), email: "me@musterbau.example".into(), ..crate::sample::sample_account() };
    let root = dir.folder().child(&account.id);
    for mail in mails {
        crate::send::file_message(&root, "inbox", mail.as_bytes(), &[], 1_797_847_200).unwrap();
    }
    let mut s = crate::test_app(dir.folder(), vec![account]);
    s.show_account(0);
    let uid = s.entries.iter().map(|entry| entry.uid).min().expect("a mail");
    let _ = s.open_message(uid);
    s
}

const FALSE_PAYPAL: &str = "Message-ID: <1@mailer.example>\r\nFrom: PayPal <a@mailer.example>\r\nTo: me@musterbau.example\r\nSubject: x\r\n\r\nExample: verify your account\r\n";

fn warning(s: &MailApp) -> Option<Warning> {
    s.open.as_ref()?.look.as_ref()?.warning.clone()
}

#[test]
fn an_opened_fraud_has_a_warning_until_the_person_says_it_is_none() {
    let dir = crate::testutil::TempDir::new("fraud-open");
    let mut s = opened(&dir, &[FALSE_PAYPAL]);
    assert_eq!(warning(&s), Some(Warning::Claims { company: "PayPal".into(), name: "mailer.example".into() }));
    assert!(matches!(asks(&mut s, "Continue", "https://mailer.example/"), Question::Suspicious { .. }));
    let (account, said) = answer(&mut s, false).expect("an answer");
    assert_eq!((account.as_str(), &said), ("me@musterbau.example", &Answer::Honest("a@mailer.example".into())));
    assert_eq!(warning(&s), None, "gone at once");
    assert_eq!(asks(&mut s, "Continue", "https://mailer.example/"), Question::No);
    // and after the next start
    Answers::save(&s.root, &account, said).unwrap();
    forget(&mut s);
    let uid = s.entries[0].uid;
    let _ = s.open_message(uid);
    assert_eq!(warning(&s), None);
}

#[test]
fn a_file_of_the_look_that_cannot_be_used_is_said_in_the_window() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("fraud-unusable");
    let mut s = opened(&dir, &[FALSE_PAYPAL]);
    let own = crate::store::MailStore::new(crate::account::account_dir(&s.root, "me@musterbau.example"));
    let uid = s.entries[0].uid;
    for file in fraud_run::FILES {
        for (text, said) in [("{ not json", "cannot read"), ("{\"version\":2}", "newer AzMail")] {
            own.put(file, text.as_bytes()).unwrap();
            forget(&mut s);
            let _ = s.open_message(uid);
            let open = s.open.as_ref().unwrap();
            let [why @ NotChecked::File(_)] = open.unchecked.as_slice() else { panic!("{file}: {:?}", open.unchecked) };
            let sentence = not_checked(why);
            assert!(sentence.contains(said) && sentence.contains(file), "{file}: {sentence}");
            assert_eq!(ends_with_a_new_list(why), said == "cannot read", "the file of a newer AzMail is of use to that one");
            assert!(warning(&s).is_some(), "what the mail itself shows still counts");
            assert_eq!(own.get(file).unwrap(), text.as_bytes());
        }
        own.delete(file).unwrap();
    }
}

const BILL: &str = "Message-ID: <1@firm.example>\r\nFrom: Dora <dora@firm.example>\r\nTo: me@musterbau.example\r\nSubject: x\r\n\r\nPlease pay to DE89 3704 0044 0532 0130 00\r\n";

/// A mail without a warning looks honest. One whose bank account nobody compared says so, with the reason.
#[test]
fn a_bank_account_that_was_not_compared_is_said_at_the_mail() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("fraud-unchecked");
    let mut s = opened(&dir, &[BILL]);
    let account = "me@musterbau.example";
    let said = |s: &MailApp| s.open.as_ref().unwrap().unchecked.clone();
    assert_eq!(said(&s), [NotChecked::NotYet]);
    for why in [NotRun::KeyringClosed("closed".into()), NotRun::KeyLost, NotRun::Failed("the disk is full".into())] {
        s.bank_pass.insert(account.into(), Pass::NotRun(why.clone()));
        look_again(&mut s);
        assert_eq!(said(&s), [NotChecked::NotRun(why)]);
        assert!(unchecked_bar(s.open.as_ref().unwrap(), &RefAny::new(0_u8)).is_some());
    }
    let store = s.store().unwrap();
    let ring = azul_storage::keyring::MemoryKeyring::new();
    s.bank_pass.insert(account.into(), fraud_run::after_sync(&s.root, account, &store, None, &ring, 1_790_757_720));
    forget(&mut s);
    look_again(&mut s);
    assert_eq!(said(&s), []);
    assert!(unchecked_bar(s.open.as_ref().unwrap(), &RefAny::new(0_u8)).is_none());
    // a mail that names no account has nothing to compare
    let dir = crate::testutil::TempDir::new("fraud-unchecked-none");
    assert_eq!(said(&opened(&dir, &[FALSE_PAYPAL])), []);
}

#[test]
fn a_mail_that_cannot_be_read_and_an_account_in_the_encrypted_part_are_said() {
    let dir = crate::testutil::TempDir::new("fraud-unread");
    let mut s = opened(&dir, &["Message-ID: <1@a.example>\r\nFrom: a@a.example\r\nSubject: x\r\nContent-Type: text/plain\r\nContent-Transfer-Encoding: x-uuencode\r\n\r\nx\r\n"]);
    assert_eq!(s.open.as_ref().unwrap().unchecked, [NotChecked::TextNotRead]);
    // the pass saw the mail without its encrypted part
    let around = Surroundings::new();
    let outside = b"Message-ID: <2@firm.example>\r\nFrom: dora@firm.example\r\nSubject: ...\r\n\r\nx\r\n";
    let look = phish::look_shown(outside, Shown { documents: &[BILL.as_bytes()], ..Default::default() }, &around);
    let uid = s.entries[0].uid;
    let store = s.store().unwrap();
    let _ = eyes(&mut s);
    if let Some(eyes) = &mut s.eyes {
        eyes.marks = Marks::of_a_read_folder(&store, "inbox");
    }
    let mut said = |folder: &str, inside: Inside, look: Option<&Look>| unchecked(&mut s, folder, uid, outside, inside, look);
    assert_eq!(said("inbox", Inside::AnOpenedPart, Some(&look)), [NotChecked::Encrypted]);
    assert_eq!(said("inbox", Inside::Nothing, Some(&look)), [NotChecked::OneOfThem]);
    assert_eq!(said("inbox", Inside::AnOpenedPart, None), [], "the person's own mail");
    // the other reasons: a folder nobody reads, nobody to compare it with, a text that is too long
    assert_eq!(said("spam", Inside::Nothing, Some(&look)), [NotChecked::OtherFolder]);
    let nobody = Look { sender: String::new(), ..look.clone() };
    assert_eq!(said("inbox", Inside::Nothing, Some(&nobody)), [NotChecked::NoSender]);
    let long = Look { extent: html::Extent::Part, named: Default::default(), ..look };
    assert_eq!(said("inbox", Inside::Nothing, Some(&long)), [NotChecked::TextNotRead]);
    let with_a_mail = Look { extent: html::Extent::Whole, attached: Attached::Mail, ..long };
    assert_eq!(said("inbox", Inside::Nothing, Some(&with_a_mail)), [NotChecked::AttachedMail]);
}

#[test]
fn an_account_beside_the_known_one_is_said_and_can_be_answered() {
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("fraud-note");
    let mut s = opened(&dir, &[BILL]);
    let has_bar = |s: &MailApp| note_bar(s.open.as_ref().unwrap(), &RefAny::new(0_u8)).is_some();
    assert!(!has_bar(&s));
    let store = s.store().unwrap();
    let _ = eyes(&mut s);
    if let Some(eyes) = &mut s.eyes {
        eyes.marks = Marks::of_a_read_folder(&store, "inbox");
        eyes.marks.beside = [fraud_run::identity(BILL.as_bytes())].into();
    }
    look_again(&mut s);
    assert!(has_bar(&s) && warning(&s).is_none());
    assert_eq!(s.open.as_ref().unwrap().unchecked, [], "it was compared");
    let (_, said) = answer(&mut s, true).expect("an answer");
    assert_eq!(said, Answer::Right(fraud_run::identity(BILL.as_bytes())));
    assert!(!has_bar(&s), "gone at once");
}

#[test]
fn what_the_person_wrote_is_not_looked_at() {
    let dir = crate::testutil::TempDir::new("fraud-own");
    let mut s = opened(&dir, &[FALSE_PAYPAL]);
    for own in ["sent", "drafts", crate::listing::OUTBOX_KEY] {
        assert_eq!(look(&mut s, own, FALSE_PAYPAL.as_bytes(), Shown::default()), None, "{own}");
    }
    assert!(look(&mut s, "inbox", FALSE_PAYPAL.as_bytes(), Shown::default()).is_some());
}

#[test]
fn a_dangerous_attachment_asks_and_an_ordinary_one_does_not() {
    let dir = crate::testutil::TempDir::new("fraud-file");
    let mail = "Message-ID: <1@mailer.example>\r\nFrom: a@mailer.example\r\nSubject: x\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=c\r\n\r\n--c\r\nContent-Type: text/plain\r\n\r\nx\r\n\
        --c\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"plan.pdf\"\r\n\r\n%PDF\r\n\
        --c\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"plan.pdf.exe\"\r\n\r\nMZ\r\n--c--\r\n";
    let s = opened(&dir, &[mail]);
    assert_eq!(file_question(&s, 0, FileWish::Open), None);
    assert!(matches!(file_question(&s, 1, FileWish::Save), Some(Ask::File { index: 1, wish: FileWish::Save, sign: FileSign::Program, .. })));
    assert_eq!(file_question(&s, 9, FileWish::Open), None);
}

#[test]
fn no_trick_of_a_page_hides_a_link_that_is_shown() {
    let link = "<a href=\"https://paypa1.test/x\">www.paypal.com</a>";
    for (at, before) in ["<svg><style></svg>", "<svg><title></svg>", "<math><title></math>", "<svg><![CDATA[><!--]]></svg>", "<title></titlex><!-- </title>", "<!-->", "<p b=c=\">", "<table><tr><svg><desc><style></desc></svg>"].iter().enumerate() {
        let dir = crate::testutil::TempDir::new(&format!("fraud-trick-{at}"));
        let mail = format!("Message-ID: <1@mailer.example>\r\nFrom: a@mailer.example\r\nSubject: x\r\nMIME-Version: 1.0\r\nContent-Type: text/html\r\n\r\n{before}{link}<!-- -->\r\n");
        let s = opened(&dir, &[&mail]);
        let shown = pages(&s, s.open.as_ref().unwrap()).concat().contains("paypa1.test");
        // a warning about a link that the page hides from the reader too is no loss
        assert!(warning(&s).is_some() || !shown, "{before}");
        assert!(shown || !before.starts_with("<svg><t"), "the test shows a link: {before}");
    }
}

#[test]
fn an_encrypted_mail_is_looked_at_when_it_is_open() {
    let dir = crate::testutil::TempDir::new("fraud-inside");
    let mut s = opened(&dir, &["Message-ID: <1@mailer.example>\r\nFrom: a@mailer.example\r\nSubject: ...\r\n\r\nx\r\n"]);
    assert_eq!((warning(&s), file_question(&s, 0, FileWish::Open)), (None, None));
    let inside = b"Subject: x\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=c\r\n\r\n--c\r\nContent-Type: text/plain\r\n\r\nx\r\n\
        --c\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"plan.pdf.exe\"\r\n\r\nMZ\r\n--c--\r\n";
    let part = crate::crypt::Part {
        view: crate::message::parse_view(inside).unwrap(),
        sanitized: None,
        inline: Vec::new(),
        bytes: Arc::new(azmail_crypt::SecretBytes::new(inside.to_vec())),
        encrypted: true,
        signed: false,
    };
    let open = s.open.as_mut().unwrap();
    let shown = crate::crypt::Shown { bar: None, rules: azmail_crypt::display::Rules::from_outside(azmail_crypt::read::Look { encrypted: true, signed: false }), parts: vec![part], busy: false, only_outside: Vec::new() };
    open.view = shown.main_view(open.view.as_ref());
    open.crypt = Some(shown);
    look_again(&mut s);
    assert_eq!(warning(&s), Some(Warning::Program { file: "plan.pdf.exe".into() }));
    assert!(matches!(file_question(&s, 0, FileWish::Open), Some(Ask::File { sign: FileSign::Program, .. })));
    // the next mail is not judged by it
    let uid = s.entries[0].uid;
    let _ = s.open_message(uid);
    assert_eq!(warning(&s), None);
}

#[test]
fn the_question_before_saving_speaks_of_saving() {
    let _words = crate::l10n::in_english();
    assert_eq!(file_text("a.exe", FileSign::Program, FileWish::Open).0, "Open a.exe?");
    assert_eq!(file_text("a.exe", FileSign::Program, FileWish::Save).0, "Save a.exe?");
}

#[test]
fn the_sample_mail_shows_each_kind_of_bar() {
    use crate::testutil::MailFolder;
    let _words = crate::l10n::in_english();
    let dir = crate::testutil::TempDir::new("fraud-sample");
    let mut s = crate::test_app(dir.folder(), vec![crate::sample::sample_account()]);
    crate::sample_fraud::install(&s.root.clone(), 1_797_847_200).unwrap();
    s.show_account(0);
    let mut said: Vec<(String, Option<String>)> = Vec::new();
    for entry in s.entries.clone() {
        let _ = s.open_message(entry.uid);
        said.push((entry.subject, warning(&s).as_ref().map(sentence)));
    }
    let of = |subject: &str| said.iter().find(|(s, _)| s == subject).and_then(|(_, said)| said.clone());
    assert_eq!(of("Your account").as_deref(), Some("This mail says it is from PayPal, but it came from mailer.example."));
    assert_eq!(of("Receipt").as_deref(), Some("paypa1.test only looks like paypal.com."));
    assert_eq!(of("Bill for September").as_deref(), Some("This bank account is new for this sender. Call them on a number you already have."));
    assert_eq!(of("Your scan").as_deref(), Some("The attachment Scan.pdf.exe is a program."));
    assert_eq!((of("New folder"), of("Spring")), (None, None), "{said:?}");
}

#[test]
fn a_code_in_a_picture_is_looked_at_like_a_link() {
    let dir = crate::testutil::TempDir::new("fraud-code");
    let mut s = opened(&dir, &["Message-ID: <1@mailer.example>\r\nFrom: a@mailer.example\r\nSubject: x\r\n\r\nx\r\n"]);
    assert_eq!(warning(&s), None);
    add_codes(&mut s, vec!["TICKET-1".into()]);
    assert_eq!(warning(&s), None);
    add_codes(&mut s, vec!["https://paypa1.test/x".into()]);
    assert_eq!(warning(&s), Some(Warning::LinkLooksLike { name: "paypa1.test".into(), real: "paypal.com".into() }));
}

#[test]
fn a_picture_of_any_kind_is_read_without_harm() {
    let picture = |format: RawImageFormat, width: usize, height: usize, bytes: usize| RawImage {
        pixels: RawImageData::U8(vec![0_u8; bytes].into()),
        width,
        height,
        premultiplied_alpha: false,
        data_format: format,
        tag: Vec::<u8>::new().into(),
    };
    for format in [RawImageFormat::R8, RawImageFormat::RG8, RawImageFormat::RGB8, RawImageFormat::BGR8, RawImageFormat::RGBA8, RawImageFormat::BGRA8, RawImageFormat::R16] {
        for (width, height, bytes) in [(0, 0, 0), (30, 30, 10), (30, 30, 3600), (usize::MAX, 2, 10)] {
            assert_eq!(codes_in(&picture(format, width, height, bytes)), Vec::<String>::new());
        }
    }
}
