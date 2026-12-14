//! Gate: the translations of the site for French, Brazilian Portuguese, Spanish, Italian and Polish do not
//! address the reader with the informal pronoun of the second person singular.
//!
//! German has its own gate (`german_formal_gate.rs`: formal Sie, the owner's rule of 2026-12-10). The site is
//! written for the polite register in the other five languages too: French "vous", Brazilian Portuguese
//! "você" (or no pronoun), Spanish "usted", Italian "Lei", Polish "Pan/Pani" (or no pronoun). A label is an
//! infinitive or a noun, a status line has no pronoun, prose that talks to the reader uses the polite form.
//!
//! What this gate checks, by words: the informal pronouns and their possessives (French "tu", "ton", "toi",
//! Spanish "tú", "tu", "ti", Italian "tu", "tuo", "ti", Polish "ty", "twój", "ciebie", Portuguese "tu", "teu",
//! "te") in the values of `doc/l10n/<code>/*.ftl`. It does not read keys, comments, the `{ ... }` placeables
//! or the tags of a message. What it cannot check: the verb form of an imperative ("Scarica", "Pobierz" are
//! the usual label of a button in Italian and Polish, and are the second person singular in form). A native
//! reader has to look at those.
//!
//! A word that is no pronoun in a language but is in the list of another one is not an issue: each language has
//! its own list.

use std::fs;
use std::path::Path;

use azul_srcgate::workspace;

/// The message of every failure.
const RULE: &str = "the translations of the site use the polite register: no informal pronoun of the second person singular";

/// The informal pronouns and possessives of each language, lower case, whole words. A word that is also a common
/// word of the language (Italian "sei" is both "six" and "you are") is not in the list.
static INFORMAL: &[(&str, &[&str])] = &[
    ("fr", &["tu", "toi", "ton", "ta", "tes", "te"]),
    (
        "pt-BR",
        &[
            "tu", "teu", "tua", "teus", "tuas", "te", "ti", "contigo", "tens", "podes", "queres",
        ],
    ),
    (
        "es",
        &[
            "tú",
            "tu",
            "tus",
            "te",
            "ti",
            "contigo",
            "vos",
            "tienes",
            "puedes",
            "eres",
            "quieres",
            "necesitas",
        ],
    ),
    (
        "it",
        &[
            "tu", "te", "ti", "tuo", "tua", "tuoi", "tue", "puoi", "hai", "vuoi", "devi",
        ],
    ),
    (
        "pl",
        &[
            "ty", "tobie", "tobą", "ciebie", "twój", "twoja", "twoje", "twoi", "twojego", "twojej",
            "twoim", "twoich", "twoimi",
        ],
    ),
];

/// The words of the values of a catalog, with the line where each stands: the value of `key = value` and its
/// continuation lines, without the comments, the placeables and the tags.
fn value_words(text: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_value = false;
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            in_value = false;
            continue;
        }
        let value = if let Some(key) = line.strip_suffix(" =").filter(|k| !k.starts_with(' ')) {
            in_value = key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            continue;
        } else if let Some((key, rest)) = line.split_once(" = ") {
            if !line.starts_with(' ') && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                in_value = true;
                rest
            } else if in_value {
                line
            } else {
                continue;
            }
        } else if in_value && line.starts_with(' ') {
            line
        } else {
            in_value = false;
            continue;
        };
        let mut plain = String::new();
        let mut depth = 0usize;
        let mut tag = false;
        for c in value.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth = depth.saturating_sub(1),
                '<' if depth == 0 => tag = true,
                '>' if depth == 0 && tag => {
                    tag = false;
                    plain.push(' ');
                }
                _ if depth == 0 && !tag => plain.push(c),
                _ => {}
            }
        }
        let mut word = String::new();
        for c in plain.chars().chain(std::iter::once(' ')) {
            if c.is_alphabetic() {
                word.extend(c.to_lowercase());
            } else if !word.is_empty() {
                out.push((index + 1, std::mem::take(&mut word)));
            }
        }
    }
    out
}

/// The informal words of one catalog text, as `line: word`.
fn informal_in(text: &str, list: &[&str]) -> Vec<String> {
    value_words(text)
        .into_iter()
        .filter(|(_, word)| list.contains(&word.as_str()))
        .map(|(line, word)| format!("line {line}: `{word}`"))
        .collect()
}

fn catalogs(base: &Path, code: &str) -> Vec<String> {
    let dir = base.join("doc/l10n").join(code);
    let Ok(files) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = files
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "ftl"))
        .map(|f| f.file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

#[test]
fn informal_words_are_found_and_polite_text_is_clean() {
    let fr = INFORMAL.iter().find(|(c, _)| *c == "fr").unwrap().1;
    assert_eq!(
        informal_in("a = Ouvre ton fichier\n", fr),
        ["line 1: `ton`"]
    );
    assert!(informal_in("a = Ouvrez votre fichier\n", fr).is_empty());
    let it = INFORMAL.iter().find(|(c, _)| *c == "it").unwrap().1;
    assert_eq!(
        informal_in("a = Se tu vuoi\n    continuare, premi\n", it),
        ["line 1: `tu`", "line 1: `vuoi`"]
    );
    assert!(
        informal_in("a = I file sono su sei dischi.\n", it).is_empty(),
        "sei is a number"
    );
    let pl = INFORMAL.iter().find(|(c, _)| *c == "pl").unwrap().1;
    assert_eq!(
        informal_in("a = Wybierz { $twoj } twój plik\n", pl),
        ["line 1: `twój`"],
        "a placeable is not read"
    );
    let es = INFORMAL.iter().find(|(c, _)| *c == "es").unwrap().1;
    assert!(
        informal_in(
            "# tu es un comentario\na = Abra <strong>su</strong> archivo\n",
            es
        )
        .is_empty(),
        "comments and tags are not read"
    );
    assert_eq!(informal_in("a =\n    { $n ->\n        [one] Abre tu archivo\n       *[other] Abra sus archivos\n    }\n", es), ["line 3: `tu`"]);
    assert_eq!(informal_in("a = Abre tu archivo\n", es), ["line 1: `tu`"]);
}

#[test]
fn site_catalogs_use_the_polite_register() {
    let base = workspace();
    let mut wrong = Vec::new();
    let mut read = 0usize;
    for (code, list) in INFORMAL {
        let files = catalogs(&base, code);
        assert!(
            !files.is_empty(),
            "{RULE}: doc/l10n/{code}/ has no .ftl file - did the layout move?"
        );
        for name in files {
            let rel = format!("doc/l10n/{code}/{name}");
            let text = fs::read_to_string(base.join(&rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
            read += 1;
            for hit in informal_in(&text, list) {
                wrong.push(format!("{rel}: {hit}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{RULE}\n{}\n({read} catalogs read)",
        wrong.join("\n")
    );
}
