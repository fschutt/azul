// Tests of imprint.rs. This file is the body of the module `imprint_test`.

use super::*;

/// The file with every field empty, except those of `set`. The values are made up for the tests.
fn file(set: &[(&str, &str)]) -> String {
    FIELDS
        .iter()
        .map(|(name, _, _)| {
            let value = set.iter().find(|(n, _)| n == name).map_or("", |(_, v)| *v);
            format!("{name} = {value:?}\n")
        })
        .collect()
}

static FULL: &[(&str, &str)] = &[
    ("name", "Test & Söhne GmbH"),
    ("represented_by", "A. Test"),
    ("street", "Testweg 1"),
    ("postal_code_and_city", "00000 Teststadt"),
    ("country", "Testland"),
    ("email", "post@test.invalid"),
    ("direct_contact", "+00 123-45678"),
    ("register", "none"),
    ("vat_id", "none"),
    ("responsible_for_content", "none"),
    ("support_email", "help@test.invalid"),
];

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// A checkout with one file in it.
fn checkout(text: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("doc")).unwrap();
    std::fs::write(dir.path().join("doc").join(FILE), text).unwrap();
    dir
}

#[test]
fn a_release_is_refused_while_a_field_is_empty_and_names_it() {
    let dir = checkout(&file(&[]));
    let error = load(dir.path(), true).unwrap_err();
    for (name, _, _) in FIELDS {
        assert!(error.contains(name), "{name}: {error}");
    }
    // one gap is enough
    let mut almost: Vec<(&str, &str)> = FULL.to_vec();
    almost.retain(|(name, _)| *name != "street");
    let dir = checkout(&file(&almost));
    let error = load(dir.path(), true).unwrap_err();
    assert!(error.contains("1 field(s): street"), "{error}");
    assert_eq!(load(dir.path(), false).unwrap().gaps(), ["street"], "an ordinary build goes on");
}

#[test]
fn a_release_with_every_field_filled_is_built() {
    let dir = checkout(&file(FULL));
    assert!(load(dir.path(), true).unwrap().gaps().is_empty());
}

#[test]
fn a_missing_file_is_an_error_in_every_build() {
    let dir = tempfile::tempdir().unwrap();
    assert!(load(dir.path(), false).is_err());
}

#[test]
fn a_value_that_is_no_answer_is_refused() {
    for (name, value) in [
        ("name", "TODO"),
        ("name", "none"),
        ("street", "Example Street 1"),
        ("email", "post"),
        ("email", "a@b"),
        ("email", "a@b.c\" onclick=\"x"),
        ("support_email", "none"),
        ("direct_contact", "0123 456"),
        ("direct_contact", "http://test.invalid"),
        ("direct_contact", "+49"),
        ("direct_contact", "+49 (0) 1234 567"),
        ("country", "a\nb"),
    ] {
        assert!(Imprint::parse(&file(&[(name, value)])).is_err(), "{name} = {value:?}");
    }
    let long = "x".repeat(VALUE_MAX + 1);
    assert!(Imprint::parse(&file(&[("name", &long)])).is_err());
    assert!(Imprint::parse(&format!("{}phone = \"\"\n", file(&[]))).unwrap_err().contains("`phone` is no field"));
    assert!(Imprint::parse("name = \"\"\n").unwrap_err().contains("`street` is missing"));
    assert!(Imprint::parse("name = ").is_err());
}

#[test]
fn a_gap_is_marked_a_none_takes_its_line_away_and_a_value_is_text() {
    let page = "- Name: {{name}}\n- Register: {{register}}\n- Mail: {{email}}\n- Call: {{direct_contact}}\n";
    let gaps = Imprint::parse(&file(&[])).unwrap().fill(page).unwrap();
    assert_eq!(gaps.matches("data-imprint-gap=").count(), 4, "{gaps}");
    let full = Imprint::parse(&file(FULL)).unwrap().fill(page).unwrap();
    assert!(!full.contains("Register"), "{full}");
    assert!(full.contains("- Name: Test &#38; Söhne GmbH\n"), "{full}");
    assert!(full.contains("<a href=\"mailto:post@test.invalid\">post&#64;test&#46;invalid</a>"), "{full}");
    assert!(full.contains("<a href=\"tel:+0012345678\">"), "{full}");
    // a value cannot add markup, of HTML or of Markdown
    let sly = Imprint::parse(&file(&[("name", "<b>*x* [y](z)")])).unwrap().fill("{{name}}").unwrap();
    assert!(!sly.contains(['<', '*', '[', '(']), "{sly}");
}

#[test]
fn a_page_that_names_an_unknown_field_is_refused() {
    let imprint = Imprint::parse(&file(&[])).unwrap();
    assert!(imprint.fill("{{fax}}").unwrap_err().contains("`fax`"));
    assert!(imprint.fill("{{name").is_err());
    assert_eq!(imprint.fill("no field {here}\n").unwrap(), "no field {here}\n");
}

/// The file of the checkout parses, and the pages of each language use every field.
#[test]
fn the_imprint_of_the_checkout_is_valid_and_its_pages_use_every_field() {
    let root = root();
    load(&root, false).unwrap_or_else(|e| panic!("{e}"));
    let dir = root.join("doc").join("docs_pages").join("legal");
    for lang in ["", ".de"] {
        let read = |slug: &str| std::fs::read_to_string(dir.join(format!("{slug}{lang}.md"))).unwrap();
        let (imprint, support) = (read("imprint"), read("support"));
        for (name, _, _) in FIELDS {
            let page = if *name == "support_email" { &support } else { &imprint };
            assert!(page.contains(&format!("{{{{{name}}}}}")), "{name} is not on the page{lang}");
        }
    }
}
