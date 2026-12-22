// Tests of imprint.rs. This file is the body of the module `imprint_test`.

use super::*;

/// A complete text of the secret. The values are made up for the tests. Each has a word that no message may hold.
static FULL: &[(&str, &str)] = &[
    ("name", "Zirkon & Söhne GmbH"),
    ("represented_by", "Zirkona Quarz"),
    ("street", "Zirkonweg 1"),
    ("postal_code_and_city", "00000 Zirkonstadt"),
    ("country", "Zirkonia"),
    ("country_de", "Zirkonien"),
    ("email", "zirkon@zirkon.test"),
    ("direct_contact", "+99 123-45678"),
    ("register", "none"),
    ("vat_id", "ZIRKON12345"),
    ("responsible_for_content", "none"),
    ("support_email", "help@zirkon.test"),
    ("mail_key", "https://zirkon.test/key.asc"),
];

/// The text of the secret: [`FULL`] with the lines of `change` in place of theirs. `None` leaves a field out.
fn text(change: &[(&str, Option<&str>)]) -> String {
    FULL.iter()
        .filter_map(|(name, value)| {
            let line = |v: &str| format!("{name} = {}\n", toml::Value::from(v));
            match change.iter().find(|(n, _)| n == name) {
                Some((_, None)) => None,
                Some((_, Some(new))) => Some(line(new)),
                None => Some(line(value)),
            }
        })
        .collect()
}

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// The error of a secret, which must hold nothing of the values.
fn refused(secret: &str) -> String {
    let error = load(&root(), Some(OsStr::new(secret))).expect_err("the build stops");
    assert!(error.starts_with(SECRET), "{error}");
    assert!(!error.to_lowercase().contains("zirkon"), "the message holds a value: {error}");
    error
}

#[test]
fn without_the_secret_the_placeholders_are_shown_and_the_build_warns_once_in_one_line() {
    for secret in [None, Some(""), Some(" \n")] {
        let imprint = load(&root(), secret.map(OsStr::new)).unwrap_or_else(|e| panic!("{e}"));
        assert!(imprint.fill("{{street}}").unwrap().contains("Musterstraße XX"));
        let warning = imprint.warning().expect("a warning");
        assert!(warning.starts_with("WARNING") && warning.contains(SECRET) && !warning.contains('\n'), "{warning}");
    }
}

/// The repository is public. A value that could be real fails here, except the ones the owner chose to show.
#[test]
fn every_value_of_the_repository_is_a_placeholder() {
    let imprint = load(&root(), None).unwrap();
    assert_eq!(imprint.values.len(), FIELDS.len());
    for (name, _, value) in &imprint.values {
        let chosen = matches!(
            (*name, value.as_str()),
            ("name", "Azlin UG (haftungsbeschränkt)") | ("country", "Germany") | ("country_de", "Deutschland") | (NEW, NONE)
        );
        assert!(chosen || is_placeholder(value), "doc/{FILE}: `{name}` is no placeholder");
    }
}

#[test]
fn a_complete_secret_wins_over_the_placeholders_and_writes_no_file() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("doc").join(FILE);
    std::fs::create_dir_all(dir.path().join("doc")).unwrap();
    std::fs::copy(root().join("doc").join(FILE), &file).unwrap();
    let before = std::fs::read(&file).unwrap();
    let imprint = load(dir.path(), Some(OsStr::new(&text(&[])))).unwrap();
    assert_eq!(imprint.warning(), None);
    assert!(imprint.fill("{{street}}, {{postal_code_and_city}}").unwrap().contains("Zirkonweg 1, 00000 Zirkonstadt"));
    assert_eq!(std::fs::read(&file).unwrap(), before, "the file of the checkout stays as it is");
    let files = walkdir::WalkDir::new(dir.path()).into_iter().filter_map(Result::ok).filter(|e| e.file_type().is_file()).count();
    assert_eq!(files, 1, "no file is added");
    // the secret does not need the file of the checkout
    std::fs::remove_file(&file).unwrap();
    assert!(load(dir.path(), Some(OsStr::new(&text(&[])))).is_ok());
    assert!(load(dir.path(), None).is_err());
    assert!(!format!("{imprint:?}").to_lowercase().contains("zirkon"), "{imprint:?}");
}

#[test]
fn a_secret_that_is_not_complete_stops_the_build_and_names_the_field() {
    for (name, optional, _) in FIELDS {
        if *name != NEW {
            assert!(refused(&text(&[(*name, None)])).contains(&format!("`{name}` is missing")));
        }
        assert!(refused(&text(&[(*name, Some(""))])).contains(&format!("`{name}` is empty")));
        let none = load(&root(), Some(OsStr::new(&text(&[(*name, Some("none"))]))));
        assert_eq!(none.is_ok(), *optional, "{name} = none");
    }
    // the placeholders of the repository are no secret, and neither is one of them
    let copied = refused(&std::fs::read_to_string(root().join("doc").join(FILE)).unwrap());
    for name in ["represented_by", "street", "postal_code_and_city", "email", "direct_contact", "register", "vat_id", "responsible_for_content", "support_email"] {
        assert!(copied.contains(&format!("`{name}` is still a placeholder")), "{name}: {copied}");
    }
}

/// The field for the key came after the secret was written: without it the build goes on, and no line speaks of a key.
#[test]
fn the_key_for_encrypted_mail_may_be_left_out() {
    let line = "- E-mail: {{email}}\n- Key: {{mail_key}}\n";
    let without = load(&root(), Some(OsStr::new(&text(&[("mail_key", None)])))).unwrap().fill(line).unwrap();
    assert!(without.contains("E-mail") && !without.contains("Key"), "{without}");
    let with = load(&root(), Some(OsStr::new(&text(&[])))).unwrap().fill(line).unwrap();
    assert!(with.contains("href=\"https://zirkon.test/key.asc\""), "{with}");
    assert!(refused(&text(&[("mail_key", Some("+99 123-45678"))])).contains("`mail_key` is no https address"));
}

#[test]
fn a_value_that_is_no_answer_is_refused_and_not_printed() {
    let long = "Zirkon".repeat(VALUE_MAX);
    for (name, value) in [
        ("name", "Zirkon TODO"),
        ("name", long.as_str()),
        ("email", "zirkon"),
        ("email", "zirkon@zirkon"),
        ("email", "zirkon@zirkon.test\" onclick=\"x"),
        ("support_email", "zirkon@@zirkon.test"),
        ("direct_contact", "0123 zirkon"),
        ("direct_contact", "http://zirkon.test"),
        ("direct_contact", "https://zirkon.invalid/form"),
        ("direct_contact", "+99"),
        ("direct_contact", "+99 (0) 1234 567"),
        ("country", "Zirkon\nia"),
        ("street", "-"),
        ("name", "?"),
        ("email", "zirkon@example.com"),
        ("email", "zirkon@mail.example.com"),
        ("direct_contact", "https://www.example.com/zirkon"),
        ("direct_contact", "https://example.com:443/zirkon"),
        ("email", "zirkon@-zirkon ltd.test"),
    ] {
        assert!(refused(&text(&[(name, Some(value))])).contains(&format!("`{name}` ")), "{name} = {value:?}");
    }
    assert!(refused(&format!("{}zirkon = \"Zirkon\"\n", text(&[]))).contains("1 unknown field(s)"));
    assert!(refused(&text(&[]).replace("country = \"Zirkonia\"", "country = 7")).contains("`country` is no text"));
}

/// The reader of TOML quotes the line it cannot read. The message of the build names the field and the line instead.
#[test]
fn a_text_that_is_no_toml_is_refused_with_the_field_and_not_with_its_line() {
    let good = "street = \"Zirkonweg 1\"\n";
    assert_eq!(text(&[]).matches(good).count(), 1);
    for bad in ["street = Zirkonweg 1\n", "street = \"Zirkonweg 1\n", "street = \"Zirkonweg\" 1\n", "street = \"Zirkon\\weg\"\n", "street = \"Zirkonweg 1\"\nstreet = \"Zirkonweg 2\"\n"] {
        let error = refused(&text(&[]).replace(good, bad));
        assert!(error.contains("`street`: line "), "{bad:?}: {error}");
    }
    assert!(refused("Zirkonweg 1").contains("line 1 is not valid TOML"));
    assert!(refused(&"# Zirkon\n".repeat(TEXT_MAX)).contains("longer than"));
}

#[cfg(unix)]
#[test]
fn a_secret_that_is_no_utf_8_stops_the_build() {
    use std::os::unix::ffi::OsStrExt;
    assert!(load(&root(), Some(OsStr::from_bytes(b"name = \"\xff\""))).unwrap_err().contains("not UTF-8"));
}

#[test]
fn a_real_value_is_no_placeholder() {
    for real in ["Max Meier", "Xaver Xander", "XXL Möbel GmbH", "Straße 10000", "+49 89 1000000", "https://azlin.io/contact", "DE123456789", "info@müller.de", "https://myexample.com/contact"] {
        assert!(!is_placeholder(real), "{real}");
    }
}

#[test]
fn a_none_takes_its_line_away_and_a_value_is_text() {
    let page = "- Name: {{name}}\n- Register: {{register}}\n- Mail: {{email}}\n- Call: {{direct_contact}}\n";
    let secret = |change: &[(&str, Option<&str>)]| load(&root(), Some(OsStr::new(&text(change)))).unwrap();
    let full = secret(&[]).fill(page).unwrap();
    assert!(!full.contains("Register"), "{full}");
    assert!(full.contains("- Name: Zirkon &#38; Söhne GmbH\n"), "{full}");
    assert!(full.contains("<a href=\"mailto:zirkon@zirkon.test\">zirkon&#64;zirkon&#46;test</a>"), "{full}");
    assert!(full.contains("<a href=\"tel:+9912345678\">"), "{full}");
    let form = secret(&[("direct_contact", Some("https://zirkon.test/a?b=1&c=2"))]).fill("{{direct_contact}}").unwrap();
    assert!(form.contains("<a href=\"https://zirkon.test/a?b=1&amp;c=2\">"), "{form}");
    // a form on this site is a link from its root: the build refuses a page with the full address, and would print it
    let own = secret(&[("direct_contact", Some("https://azul.rs/contact"))]).fill("{{direct_contact}}").unwrap();
    assert!(own.contains("<a href=\"/contact\">https"), "{own}");
    let start = secret(&[("direct_contact", Some("https://azul.rs?form=1"))]).fill("{{direct_contact}}").unwrap();
    assert!(start.contains("<a href=\"/?form=1\">"), "{start}");
    assert!(secret(&[("email", Some("info@müller.test"))]).fill("{{email}}").unwrap().contains("mailto:info@müller.test"));
    // a value cannot add markup, of HTML or of Markdown, nor a field
    let sly = secret(&[("name", Some("<b>*x* [y](z) {{email}}"))]).fill("{{name}}").unwrap();
    assert!(!sly.contains(['<', '*', '[', '(', '{', '@']), "{sly}");
}

#[test]
fn a_page_that_names_an_unknown_field_is_refused() {
    let imprint = load(&root(), None).unwrap();
    assert!(imprint.fill("{{fax}}").unwrap_err().contains("`fax`"));
    assert!(imprint.fill("{{name").is_err());
    assert_eq!(imprint.fill("no field {here}\n").unwrap(), "no field {here}\n");
}

/// The pages of each language use every field.
#[test]
fn the_pages_of_the_imprint_use_every_field() {
    let dir = root().join("doc").join("docs_pages").join("legal");
    for (lang, other) in [("", "country_de"), (".de", "country")] {
        let read = |slug: &str| std::fs::read_to_string(dir.join(format!("{slug}{lang}.md"))).unwrap();
        let (imprint, support, refunds) = (read("imprint"), read("support"), read("refunds"));
        for (name, _, _) in FIELDS.iter().filter(|(name, _, _)| *name != other) {
            let page = match *name {
                "support_email" => &support,
                NEW => &refunds,
                _ => &imprint,
            };
            assert!(page.contains(&format!("{{{{{name}}}}}")), "{name} is not on the page{lang}");
        }
    }
}
