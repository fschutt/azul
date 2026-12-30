use super::*;

fn servers(names: &[&str]) -> FileServers {
    FileServers(names.iter().map(|name| ServerName::parse(name).unwrap()).collect())
}

fn found(name: &str, bytes: &[u8]) -> Leads {
    leads(Kind::of(name).expect("a shortcut"), bytes, &servers(&["files", "nas.example.org"]))
}

fn to(host: &str) -> Leads {
    Leads::To(host.to_string())
}

fn two_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn the_kinds_are_known_by_their_names() {
    assert_eq!(Kind::of("a/Report.LNK"), Some(Kind::Link));
    assert_eq!(Kind::of("a/b.searchConnector-ms"), Some(Kind::Xml));
    for other in ["a.txt", "url", "a.url/b", "a.lnk.txt"] {
        assert_eq!(Kind::of(other), None, "{other}");
    }
}

/// S0051: the folder is shown, and Windows signs in at the computer of whoever put the file there.
#[test]
fn an_icon_or_a_target_on_another_computer_is_found() {
    for way in [
        r"\\evil\s\a.ico", "//evil/s/a.ico", r"\/evil\s", r"\\?\UNC\evil\s\a.ico", r"\??\UNC\evil\s", "file://evil/s", "file:////evil/s", r"FILE:\\evil\s",
        "file:%5C%5Cevil%5Cs", r"\\localhost\a,\\evil\s", r"location:\\evil\s", r#""\\evil\s\a.ico""#,
    ] {
        let lines = format!("[InternetShortcut]\r\nURL=https://example.org//a\r\nIconFile={way}\r\n");
        assert_eq!(found("a.url", lines.as_bytes()), to("evil"), "{way}");
        assert_eq!(found("a.scf", &[&[0xFF, 0xFE][..], two_bytes(&lines).as_slice()].concat()), to("evil"), "{way}");
        let xml = format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><libraryDescription xmlns=\"http://schemas.microsoft.com/windows/2009/library\"><url>{way}</url></libraryDescription>");
        assert_eq!(found("a.library-ms", xml.as_bytes()), to("evil"), "{way}");
    }
    // A name that only begins like an address of this computer, and a line that ends with a carriage return alone.
    assert_eq!(found("a.url", br"IconFile=\\127.example.org\s\a.ico"), to("127.example.org"));
    assert_eq!(found("a.url", br"IconFile=\\127.0.0.1\s\a.ico"), Leads::Here);
    assert_eq!(found("a.url", b"URL=http://a\rIconFile=\\\\evil\\s\\a.ico"), to("evil"));
    assert_eq!(found("a.url", b"IconFile=\\\\?\\GLOBALROOT\\Device\\Mup\\evil\\s"), to("GLOBALROOT"));
    // In a `.lnk` a text begins at any byte, and the one before it is its length: here 65, an `A`.
    for front in [&b"L\0\0\0A\0"[..], b"L\0\0\0\0A\0"] {
        let link = [front, two_bytes(r"\\evil\s\a.ico").as_slice(), b"\0\0"].concat();
        assert_eq!(found("a.lnk", &link), to("evil"));
    }
    assert_eq!(found("a.lnk", b"L\0\0\0\\\\EVIL\\s\0a"), to("EVIL"));
}

/// Windows reads the name of a computer up to the next `\` or `/`. Whoever has `evil.example` says which computer each of these is.
#[test]
fn a_sign_in_a_name_does_not_end_it() {
    for begin in ["localhost", "127.0.0.1", "files", "nas.example.org", "other", ""] {
        for sign in ["\u{3002}", "\u{ff0e}", "\u{ff61}", "\u{ad}", "\u{200b}.", "+", "=", ",", ";", "(", "\u{85}", "\u{1}"] {
            let host = format!("{begin}{sign}evil.example");
            for way in [format!(r"\\{host}\s\a.ico"), format!("//{host}/s/a.ico"), format!("file://{host}/s"), format!(r"\\?\UNC\{host}\s")] {
                assert!(matches!(found("a.url", format!("IconFile={way}\r\n").as_bytes()), Leads::To(_)), "{way:?}");
                assert_eq!(found("a.library-ms", format!("<url>{way}</url>").as_bytes()), to(&host), "{way:?}");
                let link = [&b"L\0\0\0"[..], two_bytes(&format!("{way}\0")).as_slice()].concat();
                assert_eq!(found("a.lnk", &link), to(&host), "{way:?}");
            }
        }
    }
    for known in ["localhost", "127.0.0.1", "FILES", "nas.example.org"] {
        for way in [format!(r"IconFile=\\{known}"), format!("IconFile=\\\\{known}\r\nIconIndex=0"), format!(r#"IconFile="\\{known}""#)] {
            assert_eq!(found("a.url", way.as_bytes()), Leads::Here, "{way:?}");
        }
        assert_eq!(found("a.library-ms", format!(r"<url>\\{known}</url>").as_bytes()), Leads::Here);
        assert_eq!(found("a.lnk", &two_bytes(&format!("\\\\{known}\0team"))), Leads::Here);
    }
}

/// Three rare ways to write the name of a computer.
#[test]
fn a_name_without_a_letter_with_a_space_or_over_two_lines_is_found() {
    // Signs that are neither letter nor digit and stand for some: `mgkg` and `in`.
    let signs = "\u{338e}\u{338f}\u{3002}\u{33cc}";
    assert_eq!(found("a.url", format!(r"IconFile=\\{signs}\s\a.ico").as_bytes()), to(signs));
    assert_eq!(found("a.lnk", &two_bytes(&format!("L\0\\\\{signs}\\s\0"))), to(signs));
    // Only a `.lnk` holds the options of a program.
    assert_eq!(found("a.url", b"IconFile=//a b.evil.example/s/a.ico"), to("a b.evil.example"));
    assert_eq!(found("a.library-ms", b"<url>//a b.evil.example/s</url>"), to("a b.evil.example"));
    // An address of XML goes on in the next line, and the space around it is layout.
    for end in ["\n", "\r\n", "\r"] {
        let xml = format!(r"<url>\\localhost{end}.evil.example\s</url>");
        assert_eq!(found("a.library-ms", xml.as_bytes()), to(&format!("localhost{end}.evil.example")), "{end:?}");
        assert_eq!(found("a.library-ms", format!(r"<url>{end}  \\files{end}</url>").as_bytes()), Leads::Here, "{end:?}");
    }
}

/// The name comes from the file of somebody else, and the sentence is printed in a terminal.
#[test]
fn the_sentence_shows_each_unseen_sign_as_its_number() {
    let said = to("a\u{1b}[2J\u{202e}b").refusal().unwrap();
    assert!(said.contains("<U+001B>[2J<U+202E>b"), "{said:?}");
}

#[test]
fn what_nobody_can_read_is_unclear() {
    let cases: [(&str, &[u8]); 6] = [
        ("a.url", b"[InternetShortcut.W]\r\nIconFile=+AFwAXA-evil+AFw-s"),
        ("a.url", b"\xFE\xFF\0["),
        ("a.library-ms", b"<url>&#92;&#x5c;evil\\s</url>"),
        ("a.library-ms", b"<url>\\<!-- -->\\evil\\s</url>"),
        ("a.library-ms", b"<?xml version=\"1.0\" encoding='utf-7'?><url>+AFwAXA-evil</url>"),
        ("a.library-ms", b"<\0u\0r\0l\0>\0"),
    ];
    for (name, bytes) in cases {
        assert_eq!(found(name, bytes), Leads::Unclear, "{}", String::from_utf8_lossy(bytes));
    }
    assert_eq!(found("a.lnk", &vec![b' '; usize::try_from(LOOK_BYTES).unwrap() + 1]), Leads::Unclear);
}

#[test]
fn a_shortcut_to_this_computer_the_web_or_a_server_of_the_team_is_none_of_them() {
    for lines in [
        "URL=https://example.org//a/b?next=//c/d\r\nIconFile=C:\\Windows\\a.ico",
        "URL=file:///C:/docs/a.txt",
        "URL=file://C:/docs/a.txt",
        "IconFile=C:\\\\docs\\\\a.ico",
        "IconFile=\\\\?\\C:\\a.ico",
        "IconFile=\\\\FILES\\team\\a.ico",
        "IconFile=\\\\files@SSL\\DavWWWRoot\\a.ico",
        "URL=file://nas.example.org/team",
        "",
    ] {
        assert_eq!(found("a.url", lines.as_bytes()), Leads::Here, "{lines}");
    }
    assert_eq!(found("a.lnk", &two_bytes("cscript //nologo C:\\a.vbs")), Leads::Here);
    assert_eq!(found("a.url", b"IconFile=\\\\files.evil.example\\a"), to("files.evil.example"));
    assert_eq!(found("a.url", b"IconFile=\\\\files@evil\\a"), to("files@evil"));
}

#[test]
fn the_name_of_a_server_is_one_name() {
    assert_eq!(ServerName::parse(" \\\\Files.Example.org. ").unwrap().as_str(), "files.example.org");
    assert_eq!(ServerName::parse("  "), Err(NoServer::Empty));
    assert_eq!(ServerName::parse("files\\team"), Err(NoServer::Character('\\')));
    assert_eq!(ServerName::parse("*"), Err(NoServer::Character('*')));
    assert_eq!(ServerName::parse(&"a".repeat(254)), Err(NoServer::TooLong));
    assert_eq!(FileServers::parse("Files, \\\\nas;").map(|servers| servers.to_string()), Ok(String::from("files, nas")));
    assert_eq!(FileServers::parse("files, a/b"), Err(NoServer::Character('/')));
    let read: FileServers = serde_json::from_str(r#"["Files"]"#).unwrap();
    assert_eq!(read, servers(&["files"]));
    assert!(serde_json::from_str::<FileServers>(r#"["*"]"#).is_err());
}
