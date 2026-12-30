use azlin_proto::placement::fixture;
use azlin_proto::placement::sign::key_trust;
use azul_crypto::rng::testing::SeqRng;
use azul_crypto::rng::OsRng;

use super::*;
use crate::root::{Gone, KnownKeys};

/// Made up, like every key here: 58 letters that no program has made.
const EXPORT: &str = "AGE-SECRET-KEY-1QPZRY9X8GF2TVDW0S3JN54KHCE6MUA7LQPZRY9X8GF2TVDW0S3JN54KHCE";
const DAY: i64 = 1_798_588_800;
const PASSWORD: &str = "p%ss w\u{f6}rd:";

fn copy() -> OffsiteCopy {
    OffsiteCopy {
        url: "https://dav.example.net/azlin/".to_string(),
        login: ReadOnlyLogin::proven("reader", PASSWORD, WriteTried::Refused).unwrap(),
        seal: Secret::new([7; 32]),
        roots: Vec::new(),
    }
}

fn about(copy: OffSite) -> About {
    About {
        cluster: ClusterName::parse(fixture::CLUSTER).unwrap(),
        made: UnixSecs::new(DAY + 3_600),
        copy,
        export: ExportKey::parse(EXPORT).unwrap(),
    }
}

fn kit_with(copy: OffSite) -> RecoveryKit {
    RecoveryKit::make(about(copy), fixture::root(), &mut SeqRng::counting(9, 64)).unwrap()
}

fn kit() -> RecoveryKit {
    kit_with(OffSite::At(Box::new(copy())))
}

fn same(one: &RecoveryKit, other: &RecoveryKit) {
    assert_eq!(one.cluster, other.cluster);
    assert_eq!(one.made, other.made);
    assert_eq!(one.root(), other.root());
    assert_eq!(one.next_map_key, other.next_map_key);
    assert_eq!(one.approver, other.approver);
    assert_eq!(one.copy, other.copy);
    assert_eq!(one.export, other.export);
}

#[test]
fn the_kit_comes_back_from_its_text() {
    let mut wide = copy();
    wide.roots = vec![
        "-----BEGIN CERTIFICATE-----\nQUJD\n-----END CERTIFICATE-----".to_string(),
        "-----BEGIN CERTIFICATE-----\nREVG\n-----END CERTIFICATE-----".to_string(),
    ];
    for kit in [
        kit(),
        kit_with(OffSite::None),
        kit_with(OffSite::At(Box::new(wide))),
    ] {
        same(&kit, &RecoveryKit::from_text(&kit.to_text()).unwrap());
    }
    assert_eq!(kit().made().get(), DAY, "the sheet names the day only");
}

/// A person types in small letters, with `o` for `0`, over more rows than the sheet has.
#[test]
fn a_person_may_type_the_secrets_as_he_reads_them() {
    let kit = kit();
    let text = kit.to_text();
    let mut typed = String::new();
    for line in text.lines() {
        let secret = ["root: ", "next-map-key: ", "approver: ", "copy-key: "]
            .iter()
            .find_map(|name| Some((*name, line.strip_prefix(name)?)));
        match secret.and_then(|(name, rest)| Some((name, rest.rsplit_once(" =")?))) {
            Some((name, (value, digits))) => {
                let value = value.to_lowercase().replace('0', "o").replace('-', " \n ");
                typed.push_str(&format!("{name}{value} ={digits}\n\n"));
            }
            None => typed.push_str(&format!("{line}\n")),
        }
    }
    assert_ne!(typed, *text);
    same(&kit, &RecoveryKit::from_text(&typed).unwrap());
}

/// Every single letter that is typed wrong is found, and in a line with a value the answer names the line.
#[test]
fn one_wrong_letter_anywhere_gives_no_kit() {
    let text = kit().to_text();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        for (inside, letter) in line.char_indices() {
            if letter.is_whitespace() {
                continue;
            }
            for wrong in ['2', '7', 'q', 'W', '%', '='] {
                // `O` for `0` and small letters are no typing errors in a secret
                if wrong.eq_ignore_ascii_case(&letter) {
                    continue;
                }
                let mut typed = text.to_string();
                typed.replace_range(at + inside..at + inside + 1, &wrong.to_string());
                let read = RecoveryKit::from_text(&typed);
                assert!(read.is_err(), "{letter} as {wrong} in {}", &line[..4]);
            }
        }
        at += line.len();
    }
    let root = text.find("root: ").unwrap() + "root: ".len();
    let wrong = if text[root..].starts_with('2') {
        "3"
    } else {
        "2"
    };
    let mut typed = text.to_string();
    typed.replace_range(root..=root, wrong);
    assert_eq!(
        RecoveryKit::from_text(&typed).unwrap_err(),
        KitError::Mistyped(Part::Root)
    );
}

#[test]
fn two_letters_that_changed_places_are_found() {
    let text = kit().to_text();
    let bytes = text.as_bytes();
    for at in 0..bytes.len() - 1 {
        let (one, other) = (bytes[at], bytes[at + 1]);
        if one == other || one.is_ascii_whitespace() || other.is_ascii_whitespace() {
            continue;
        }
        let mut typed = bytes.to_vec();
        typed.swap(at, at + 1);
        // a hyphen in a secret is there for the eye: where it stands does not count
        let secret = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
        let for_the_eye = (one == b'-' && secret(other)) || (other == b'-' && secret(one));
        let typed = String::from_utf8(typed).unwrap();
        if let Ok(read) = RecoveryKit::from_text(&typed) {
            assert!(for_the_eye, "places {at} and {} of the text", at + 1);
            same(&kit(), &read);
        }
    }
}

/// A line that was left out, typed twice or taken from another sheet.
#[test]
fn lines_of_two_sheets_give_no_kit() {
    let text = kit().to_text();
    for left_out in 1..text.lines().count() {
        let typed: Vec<&str> = text
            .lines()
            .enumerate()
            .filter(|(nr, _)| *nr != left_out)
            .map(|(_, line)| line)
            .collect();
        assert!(
            RecoveryKit::from_text(&typed.join("\n")).is_err(),
            "{left_out}"
        );
    }
    let root = text.lines().find(|l| l.starts_with("root:")).unwrap();
    let twice = text.replace(root, &format!("{root}\n{root}"));
    assert_eq!(
        RecoveryKit::from_text(&twice).unwrap_err(),
        KitError::Twice(Part::Root)
    );
    let other = RecoveryKit::make(
        about(OffSite::At(Box::new(copy()))),
        fixture::root_of(2),
        &mut SeqRng::counting(9, 64),
    )
    .unwrap()
    .to_text();
    let other_root = other.lines().find(|l| l.starts_with("root:")).unwrap();
    assert_eq!(
        RecoveryKit::from_text(&text.replace(root, other_root)).unwrap_err(),
        KitError::NotWhole
    );
}

#[test]
fn a_text_that_is_no_kit_is_told_from_a_later_one() {
    let text = kit().to_text();
    let later = text.replacen("kit-1", "kit-2", 1);
    assert_eq!(
        RecoveryKit::from_text(&later).unwrap_err(),
        KitError::OtherVersion
    );
    for not in ["", "azlin-root-key-1 a b", "root: 1234 =aaaaaa"] {
        assert_eq!(
            RecoveryKit::from_text(not).unwrap_err(),
            KitError::NotAKit,
            "{not}"
        );
    }
    let long = format!("{}{}", text.as_str(), " ".repeat(20_000));
    assert_eq!(
        RecoveryKit::from_text(&long).unwrap_err(),
        KitError::TooLong
    );
}

/// The sheet of a cluster without a copy says so, and a line about a copy in it is refused instead of passed over.
/// RED when one typing error in the ninth line sends the person back to the first one.
#[test]
fn a_typing_error_costs_one_line() {
    let kit = kit();
    let text = kit.to_text();
    let mut typing = Typing::default();
    let mut whole = None;
    // he leaves out the line `root:` and types it before the last one
    let (root, rest): (Vec<&str>, Vec<&str>) =
        text.lines().partition(|line| line.starts_with("root:"));
    let (last, first) = rest.split_last().expect("lines");
    for line in first.iter().chain(&root).chain([last]) {
        let digit = line.len() - 1;
        let other = if line.ends_with('0') { "1" } else { "0" };
        let wrong = format!("{}{other}", &line[..digit]);
        let why = match line.split_once(':') {
            None => KitError::OtherVersion,
            Some(("all", _)) => KitError::NotWhole,
            Some((name, _)) => KitError::Mistyped(Part::named(name).expect("a part")),
        };
        assert_eq!(typing.line(&wrong).expect_err(line), why);
        match typing.line(line).expect(line) {
            Typed::GoesOn => assert!(whole.is_none()),
            Typed::Whole(read) => whole = Some(read),
        }
    }
    same(&whole.expect("the last line ends the sheet"), &kit);

    let mut typing = Typing::default();
    for line in ["roots: 1", "root 1", "azlin", "=5b1c02"] {
        assert_eq!(typing.line(line).expect_err(line), KitError::UnknownLine);
    }
    assert!(typing.line("").is_ok(), "an empty line");
    assert!(typing.line(root[0]).is_ok());
    let early = typing.line(last).expect_err("too early");
    assert_eq!(early, KitError::NotWhole);
    assert!(!format!("{typing:?}").contains("root"), "{typing:?}");
}

/// RED when somebody who took a line from the sheet of last year can never finish: every line is right by itself, and the last one is refused
/// for ever.
#[test]
fn lines_of_two_sheets_are_put_right() {
    let last_year = kit_with(OffSite::None);
    let (new, old) = (kit(), last_year.to_text());
    let text = new.to_text();
    let begins = |text: &str, word: &str| {
        let mut lines = text.lines();
        lines.find(|line| line.starts_with(word)).map(String::from)
    };
    let last = begins(&text, "all:").expect("the last line");

    // the wrong line is typed once more, from the right sheet
    let mut typing = Typing::default();
    for line in text.lines().filter(|line| *line != last) {
        assert!(typing.line(line).is_ok());
    }
    let other = begins(&old, "copy-url:").expect("a line");
    assert!(typing.line(&other).is_ok());
    assert_eq!(typing.line(&last).expect_err("mixed"), KitError::NotWhole);
    let right = begins(&text, "copy-url:").expect("a line");
    assert!(typing.line(&right).is_ok());
    let Ok(Typed::Whole(read)) = typing.line(&last) else {
        panic!("the lines are of one sheet now")
    };
    same(&read, &new);

    // or he begins anew: the first line of a sheet takes every line before it away
    let mut typing = Typing::default();
    for line in text.lines().filter(|line| *line != last) {
        assert!(typing.line(line).is_ok());
    }
    let mut whole = None;
    for line in old.lines() {
        if let Typed::Whole(read) = typing.line(line).expect("a line") {
            whole = Some(read);
        }
    }
    same(&whole.expect("the sheet of last year"), &last_year);
}

#[test]
fn a_kit_without_a_copy_says_that_there_is_none() {
    let mut lines = kit_text::read(&kit_with(OffSite::None).to_text()).unwrap();
    assert!(kit_with(OffSite::None)
        .to_text()
        .contains("copy-url: none ="));
    lines.push((Part::CopyUser, letters("reader")));
    assert_eq!(
        RecoveryKit::from_text(&kit_text::write(&lines)).unwrap_err(),
        KitError::Unexpected(Part::CopyUser)
    );
    lines.retain(|(part, _)| !matches!(part, Part::CopyUser | Part::CopyUrl));
    assert_eq!(
        RecoveryKit::from_text(&kit_text::write(&lines)).unwrap_err(),
        KitError::Missing(Part::CopyUrl)
    );
}

#[test]
fn a_login_that_can_write_comes_into_no_kit() {
    let login = |tried| ReadOnlyLogin::proven("u", "p", tried).unwrap_err();
    assert_eq!(login(WriteTried::Taken), KitError::LoginWrites);
    assert_eq!(login(WriteTried::NoAnswer), KitError::LoginNotTried);
    assert_eq!(
        ReadOnlyLogin::proven("u", " ", WriteTried::Refused).unwrap_err(),
        KitError::Empty(Part::CopyPassword)
    );
}

/// The codes hold what a code of AzCtl can hold, and give the kit back in any order, also with one that was read twice.
#[test]
fn the_codes_give_the_kit_back() {
    let mut wide = copy();
    let pem = format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----",
        "QUJD\n".repeat(400)
    );
    wide.roots = vec![pem];
    let kit = kit_with(OffSite::At(Box::new(wide)));
    let codes = kit.to_codes();
    assert!(codes.len() > 2);
    assert!(codes.iter().all(|code| code.len() <= 666));
    let mut read: Vec<&str> = codes.iter().map(|code| code.as_str()).rev().collect();
    read.push(codes[0].as_str());
    same(&kit, &RecoveryKit::from_codes(&read).unwrap());

    let of = codes.len();
    assert_eq!(
        RecoveryKit::from_codes(&read[1..]).unwrap_err(),
        KitError::CodeMissing { nr: of, of }
    );
    let small = kit_with(OffSite::None).to_codes();
    assert_eq!(
        RecoveryKit::from_codes(&[codes[0].as_str(), small[0].as_str()]).unwrap_err(),
        KitError::CodesMixed
    );
    assert!(RecoveryKit::from_codes(&[]).is_err());

    // one field takes both: what a phone read, line by line, and the text of the sheet
    let scanned = format!("\n{}\r\n", read.join("\r\n\r\n"));
    same(&kit, &RecoveryKit::read(&scanned).unwrap());
    same(&kit, &RecoveryKit::read(&kit.to_text()).unwrap());
    assert_eq!(RecoveryKit::read("").unwrap_err(), KitError::NotAKit);
}

/// No secret of the kit gets into a log by `{:?}` or by an error.
#[test]
fn no_secret_is_printed() {
    let kit = kit();
    let OffSite::At(copy) = kit.copy() else {
        panic!("a kit with a copy")
    };
    let shown = format!(
        "{kit:?} {:?} {:?} {:?}",
        kit.copy(),
        copy.login,
        kit.export()
    );
    let root = code(kit.root_key().seed());
    for secret in [root.as_str(), PASSWORD, EXPORT, &azlin_proto::hex(&[7; 32])] {
        assert!(!shown.contains(secret));
    }
    let wrong = kit.to_text().replacen("made: 2", "made: 3", 1);
    let said = RecoveryKit::from_text(&wrong).unwrap_err().to_string();
    assert_eq!(said, "the line `made` has a typing error");
}

/// The seeds are drawn anew for each kit, and the approver's key is neither the root key nor a map key of the same seed.
#[test]
fn each_kit_has_keys_of_its_own() {
    let make = || {
        RecoveryKit::make(about(OffSite::None), fixture::root(), &mut OsRng)
            .unwrap()
            .approver_public()
            .unwrap()
    };
    assert_ne!(make(), make());
    let mut same_seed = kit();
    same_seed.approver = Secret::new(*same_seed.root.seed());
    let approver = same_seed.approver_public().unwrap();
    assert_ne!(approver.root_id(), same_seed.root());
}

#[test]
fn a_name_or_a_value_that_does_not_fit_the_sheet_is_refused() {
    let make = |about| RecoveryKit::make(about, fixture::root(), &mut SeqRng::counting(1, 64));
    let mut long = copy();
    long.roots = vec!["x".repeat(20_000)];
    let long = about(OffSite::At(Box::new(long)));
    assert_eq!(make(long).unwrap_err(), KitError::TooLong);
    let no_random = RecoveryKit::make(
        about(OffSite::None),
        fixture::root(),
        &mut SeqRng::new(&[1; 40]),
    );
    assert_eq!(no_random.unwrap_err(), KitError::Crypto(CryptoError::Rng));
    for not in ["", "age1abc", &EXPORT[..73], &EXPORT.replace('Q', "B")] {
        assert_eq!(ExportKey::parse(not).unwrap_err(), KitError::NotAnExportKey);
    }
}

/// The operator's computer has a strong key, an age key from before it, or both, and an export is sealed to one of them.
#[test]
fn the_kit_keeps_each_key_that_opens_an_export() {
    let strong = format!("s3:{}", b64(&[0x5a; 32]));
    let both = format!("{strong} {EXPORT}");
    for (entry, lines) in [
        (EXPORT, [false, true]),
        (strong.as_str(), [true, false]),
        (both.as_str(), [true, true]),
    ] {
        let mut about = about(OffSite::None);
        about.export = ExportKey::parse(entry).unwrap();
        let kit = RecoveryKit::make(about, fixture::root(), &mut SeqRng::counting(9, 64)).unwrap();
        let text = kit.to_text();
        let has = ["\ndatabases: ", "\ndatabases-older: "].map(|line| text.contains(line));
        assert_eq!(has, lines, "{entry}");
        let again = RecoveryKit::from_text(&text).unwrap();
        assert_eq!(*again.export().entry(), entry);
    }
    let swapped = format!("{EXPORT} {strong}");
    assert_eq!(*ExportKey::parse(&swapped).unwrap().entry(), both);
    let short = format!("s3:{}", b64(&[0x5a; 31]));
    for not in [
        short,
        "s3:".to_string(),
        format!("{strong} {strong}"),
        format!("{EXPORT} {EXPORT}"),
        format!("{both} more"),
    ] {
        assert_eq!(
            ExportKey::parse(&not).unwrap_err(),
            KitError::NotAnExportKey
        );
    }
}

/// A kit lies in the safe for years. Each thing that changed meanwhile is named, and what could not be checked is no "fits".
#[test]
fn an_old_kit_is_told_from_one_that_still_fits() {
    let kit = kit();
    let row = fixture::vouched(&fixture::map_key(0), DAY);
    let issuer = fixture::issuer();
    let trust = key_trust(Some(&issuer), &[], std::slice::from_ref(&row));
    let seal = Secret::new([7; 32]);
    let url = "https://dav.example.net/azlin/";
    let good = Now {
        issuer,
        map_keys: &trust,
        copy: CopyNow::At {
            url,
            seal: &seal,
            login: LoginNow::Reads,
        },
        export: ExportNow::Opens,
    };
    let none = kit.misfits(&good);
    assert!(none.is_empty(), "{none:?}");
    let without = kit_with(OffSite::None).misfits(&good);
    assert_eq!(without, [Misfit::CopyNotNamed]);

    let next = kit
        .new_map_key(
            KnownKeys::Running(std::slice::from_ref(&row)),
            Gone::Lost,
            UnixSecs::new(DAY),
            &mut OsRng,
        )
        .unwrap();
    let used = key_trust(Some(&issuer), &[row], &[next.row]);
    let other_seal = Secret::new([8; 32]);
    let changed = Now {
        issuer: fixture::issuer_for(&fixture::root_of(2), "eu2"),
        map_keys: &used,
        copy: CopyNow::At {
            url: "https://other.example.net/",
            seal: &other_seal,
            login: LoginNow::Refused,
        },
        export: ExportNow::StaysClosed,
    };
    assert_eq!(
        kit.misfits(&changed),
        [
            Misfit::OtherCluster,
            Misfit::OtherRoot,
            Misfit::MapKeyUsed,
            Misfit::CopyMoved,
            Misfit::OtherSeal,
            Misfit::LoginRefused,
            Misfit::ExportStaysClosed
        ]
    );
    let nobody = MapTrust::default();
    let silent = Now {
        issuer,
        map_keys: &nobody,
        copy: CopyNow::At {
            url,
            seal: &seal,
            login: LoginNow::NoAnswer,
        },
        export: ExportNow::NotTried,
    };
    assert_eq!(
        kit.misfits(&silent),
        [
            Misfit::MapKeysNotRead,
            Misfit::LoginNotTried,
            Misfit::ExportNotTried
        ]
    );
    let gone = Now {
        issuer,
        map_keys: &trust,
        copy: CopyNow::None,
        export: ExportNow::Opens,
    };
    assert_eq!(kit.misfits(&gone), [Misfit::CopyGone]);
}

/// A sheet lies in a safe for years, so every later version reads this one. A second program made it from the description of the form,
/// with stand-in keys: the bytes 1 to 160 in a row.
const PRINTED: &str = "\
azlin-recovery-kit-1
cluster: eu1 =d797af
made: 2026-12-30 =5736af
root: 0410-6105-0R3G-G28A-1C60-T3GF-208H-44RM-2MB1-E60S-38DH-R78Y-3WG0 =02b8c8
next-map-key: 44H2-6915-4RKJ-GA9A-5CP2-TBHF-60RK-4CSM-6MV3-EE1S-78XK-RF9Y-7X00 =f78e68
approver: 8514-6H25-8S3M-GJAA-9D64-TKJF-A18N-4MTM-ANB5-EP2S-B9DN-RQAY-BXG0 =85ca44
copy-url: https://dav.example.org/azlin/ =2df137
copy-user: reader =518f21
copy-password: only%20reads:%20100%25 =1af459
copy-key: C5H6-6S35-CSKP-GTBA-DDP6-TVKF-E1RQ-4WVM-ENV7-EY3S-F9XQ-RZBY-FY00 =26c6d8
databases: G618-7145-GT3R-H2CA-HE68-V3MF-J28S-54WM-JPB9-F64S-KADS-S7CY-KYG0 =b4caf7
all: =e1140c271978d3dc41484b57
";

#[test]
fn a_sheet_that_was_printed_in_2026_is_still_read() {
    let run =
        |first: u8| -> [u8; 32] { std::array::from_fn(|at| first + u8::try_from(at).unwrap()) };
    let kit = RecoveryKit::from_text(PRINTED).unwrap();
    assert_eq!(kit.cluster().as_str(), "eu1");
    assert_eq!(kit.made().get(), DAY);
    assert_eq!(*kit.root.seed(), run(1));
    assert_eq!(*kit.next_map_key.expose(), run(33));
    assert_eq!(*kit.approver.expose(), run(65));
    let OffSite::At(copy) = kit.copy() else {
        panic!("the sheet names a copy")
    };
    assert_eq!(copy.url, "https://dav.example.org/azlin/");
    assert_eq!(copy.login.user(), "reader");
    assert_eq!(copy.login.password(), "only reads: 100%");
    assert_eq!(*copy.seal.expose(), run(97));
    assert_eq!(*kit.export().strong().unwrap().expose(), run(129));
    assert_eq!(*kit.to_text(), *PRINTED, "and it is still written so");
}
