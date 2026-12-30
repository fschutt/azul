use std::cell::Cell;

use super::*;

struct Ring {
    value: Option<&'static str>,
    broken: bool,
    reads: Cell<u32>,
}

impl Keyring for Ring {
    fn has(&self, _name: &Name) -> Result<bool, String> {
        if self.broken {
            Err("locked".to_string())
        } else {
            Ok(self.value.is_some())
        }
    }

    fn read(&self, _name: &Name) -> Kept {
        self.reads.set(self.reads.get() + 1);
        self.value.map_or(Kept::Missing, |v| {
            Kept::Found(Zeroizing::new(v.to_string()))
        })
    }
}

struct Person {
    there: There,
    asked: u32,
}

impl Presence for Person {
    fn confirm(&mut self, _why: &str) -> There {
        self.asked += 1;
        self.there
    }
}

struct Typist {
    types: &'static str,
    asked: u32,
}

impl Prompt for Typist {
    fn ask_hidden(&mut self, _question: &str) -> Result<Zeroizing<String>, NoSecret> {
        self.asked += 1;
        Ok(Zeroizing::new(self.types.to_string()))
    }
}

struct Bed {
    ring: Ring,
    person: Person,
    typist: Typist,
}

fn bed() -> Bed {
    Bed {
        ring: Ring {
            value: Some("from-the-ring"),
            broken: false,
            reads: Cell::new(0),
        },
        person: Person {
            there: There::Yes,
            asked: 0,
        },
        typist: Typist {
            types: "typed",
            asked: 0,
        },
    }
}

fn ways<'a>(bed: &'a mut Bed, stdin: &'a mut &'static [u8]) -> Ways<'a> {
    Ways {
        stdin: Stdin {
            read: stdin,
            is_terminal: false,
        },
        credentials: None,
        keyring: &bed.ring,
        presence: &mut bed.person,
        prompt: &mut bed.typist,
        unlocked: Unlocked::default(),
    }
}

fn name() -> Name {
    Name::parse("turso-token").unwrap()
}

fn value(read: Result<(Secret, Source), NoSecret>) -> Result<(String, Source), NoSecret> {
    read.map(|(secret, from)| (secret.expose().to_string(), from))
}

#[test]
fn a_secret_in_the_argument_list_is_refused() {
    assert_eq!(
        Said::of_argument(Some("abc123")),
        Err(NoSecret::GivenAsArgument)
    );
    assert_eq!(Said::of_argument(Some("-")), Ok(Said::Stdin));
    assert_eq!(Said::of_argument(None), Ok(Said::NotSaid));
}

#[test]
fn a_dash_reads_the_standard_input_and_asks_nobody() {
    let (mut bed, mut stdin) = (bed(), &b"piped\r\n"[..]);
    let read =
        value(ways(&mut bed, &mut stdin).read(&name(), "the token", Said::Stdin, Instant::now()));
    assert_eq!(read, Ok(("piped".to_string(), Source::Stdin)));
    assert_eq!(
        (bed.person.asked, bed.typist.asked, bed.ring.reads.get()),
        (0, 0, 0)
    );
}

#[test]
fn a_dash_at_a_terminal_asks_at_the_hidden_prompt() {
    let (mut bed, mut stdin) = (bed(), &b"would be shown"[..]);
    let mut ways = ways(&mut bed, &mut stdin);
    ways.stdin.is_terminal = true;
    assert_eq!(
        value(ways.read(&name(), "the token", Said::Stdin, Instant::now())),
        Ok(("typed".to_string(), Source::Prompt))
    );
}

#[test]
fn an_empty_or_endless_standard_input_is_no_secret() {
    for (input, why) in [
        (&b"\n"[..], NoSecret::Empty(Source::Stdin)),
        (&b"\xff\xfe"[..], NoSecret::NotText(Source::Stdin)),
    ] {
        let (mut bed, mut stdin) = (bed(), input);
        assert_eq!(
            value(ways(&mut bed, &mut stdin).read(
                &name(),
                "the token",
                Said::Stdin,
                Instant::now()
            )),
            Err(why)
        );
    }
    let mut bed = bed();
    let mut endless = io::repeat(b'a');
    let mut stdin: &'static [u8] = b"";
    let mut ways = ways(&mut bed, &mut stdin);
    ways.stdin.read = &mut endless;
    assert_eq!(
        value(ways.read(&name(), "the token", Said::Stdin, Instant::now())),
        Err(NoSecret::TooLong(Source::Stdin))
    );
}

#[test]
fn the_keyring_is_read_after_the_person_was_there_and_stays_open_for_five_minutes() {
    let (mut bed, mut stdin) = (bed(), &b""[..]);
    let start = Instant::now();
    {
        let mut ways = ways(&mut bed, &mut stdin);
        for later in [0, 299, 300] {
            let read = value(ways.read(
                &name(),
                "the token",
                Said::NotSaid,
                start + Duration::from_secs(later),
            ));
            assert_eq!(read, Ok(("from-the-ring".to_string(), Source::Keyring)));
        }
    }
    // asked at the start and again when the five minutes were over
    assert_eq!(bed.person.asked, 2);
}

#[test]
fn a_person_who_says_no_gets_neither_the_keyring_nor_a_prompt() {
    let (mut bed, mut stdin) = (bed(), &b""[..]);
    bed.person.there = There::No;
    let read =
        value(ways(&mut bed, &mut stdin).read(&name(), "the token", Said::NotSaid, Instant::now()));
    assert_eq!(read, Err(NoSecret::NotConfirmed));
    assert_eq!((bed.ring.reads.get(), bed.typist.asked), (0, 0));
}

#[test]
fn where_nobody_can_be_recognised_the_keyring_stays_shut_and_the_secret_is_typed() {
    let (mut bed, mut stdin) = (bed(), &b""[..]);
    bed.person.there = There::NoWay;
    let read =
        value(ways(&mut bed, &mut stdin).read(&name(), "the token", Said::NotSaid, Instant::now()));
    assert_eq!(read, Ok(("typed".to_string(), Source::Prompt)));
    assert_eq!(bed.ring.reads.get(), 0);
}

#[test]
fn a_keyring_that_fails_is_not_an_empty_one() {
    let (mut bed, mut stdin) = (bed(), &b""[..]);
    bed.ring.broken = true;
    let read =
        value(ways(&mut bed, &mut stdin).read(&name(), "the token", Said::NotSaid, Instant::now()));
    assert_eq!(read, Err(NoSecret::KeyringFailed("locked".to_string())));
    assert_eq!(bed.typist.asked, 0);
}

#[test]
fn a_service_reads_its_credential_file_and_no_keyring() {
    let folder = std::env::temp_dir().join(format!("azlin-secret-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("turso-token"), "of-the-service\n").unwrap();
    let (mut bed, mut stdin) = (bed(), &b""[..]);
    let mut ways = ways(&mut bed, &mut stdin);
    ways.credentials = Some(folder.clone());
    let read = value(ways.read(&name(), "the token", Said::NotSaid, Instant::now()));
    std::fs::remove_file(folder.join("turso-token")).unwrap();
    std::fs::remove_dir(&folder).unwrap();
    assert_eq!(
        read,
        Ok(("of-the-service".to_string(), Source::CredentialFile))
    );
}

#[test]
fn a_name_cannot_point_at_another_file() {
    for wrong in ["", "..", ".hidden", "a/b", "A", "a b", &"a".repeat(65)] {
        assert_eq!(Name::parse(wrong), None, "{wrong}");
    }
    assert!(Name::parse("db.token_1-x").is_some());
}

#[test]
fn a_secret_is_not_printed() {
    let (mut bed, mut stdin) = (bed(), &b"hunter2"[..]);
    let read = ways(&mut bed, &mut stdin).read(&name(), "the token", Said::Stdin, Instant::now());
    assert!(!format!("{read:?}").contains("hunter2"));
}
