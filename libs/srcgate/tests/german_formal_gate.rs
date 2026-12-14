//! Gate: German text that a user reads never addresses the person informally - no du, dein, dir,
//! dich, euch, euer, and no du-imperative ("Öffne die Datei", "und klicke auf OK").
//!
//! The owner decided on 2026-12-10 that all German text of the apps and the site is formal, and
//! gave four classes:
//!
//! 1. action labels (buttons, menu and ribbon entries, tab names): the infinitive or a noun
//!    ("Datei öffnen", "Zu Zeile gehen", "Speichern");
//! 2. status lines, ending in an ellipsis: the short app voice, no pronoun ("Warte auf die
//!    Position ...", "Suche ...");
//! 3. technical messages (errors, warnings, notices with a next step): impersonal, a fact as a
//!    noun or participle and the next step as the bare infinitive ("Datei nicht gefunden.",
//!    "Adresse prüfen.");
//! 4. explanatory prose and dialogs that really talk to the person ("Möchten Sie die Änderungen
//!    speichern?"): Sie, Ihr, Ihnen, and a wording without a pronoun when that costs nothing.
//!
//! This gate checks what can be checked by words: it flags the informal forms and nothing else.
//! It does not flag "Sie", "Ihr" or "Ihnen" (a message in class 3 should not hold them either,
//! but a dialog in class 4 may), and it does not flag the infinitive of a label or the app voice
//! of a status line.
//!
//! What it reads:
//!
//! - the values of every `{apps,libs,examples}/*/resources/de.ftl`: not the keys, not the comments, not the
//!   `{ ... }` placeables (so `{ $dir }` is none and a selector header is none);
//! - the German string literals of the Rust tables named in [`RUST_TABLES`], in the shipped code
//!   (test items are not read): the value of a `de:` field, and any string with an umlaut or a
//!   German function word.
//!
//! What it knows, and what it cannot: it matches whole words. The pronouns du, dich, dir, dein*,
//! euch and euer* are found anywhere. A du-imperative is found only at the start of a clause (the
//! start of the text, after `. ! ? : ; ( ,` or a dash, or after `und`, `oder`, `dann`, `bitte` and
//! the like), so a noun such as "Klick zum Wechseln" or "die Sperre" is none, and not in a status
//! line (a value that ends in `...` or `…`). A plural "ihr" is not found: it cannot be told from
//! the third person ("ihr Text") without parsing German. A word that is a verb form and a menu name
//! ("Gehe zu" of the macOS Finder) is a hit and goes in `german_formal_allow.txt` with its reason,
//! one line each. An entry that no hit uses fails the gate, so the list cannot go stale.
//!
//! The rule's own cases are here: informal text that must be found, and formal text, labels,
//! impersonal messages and status lines that must not.

use std::fs;
use std::path::Path;

use azul_srcgate::lex::{lex, without_tests, Tok};
use azul_srcgate::workspace;

/// The message of every failure.
const RULE: &str = "German text is formal Sie, Ihr, Ihnen; see the owner's rule of 2026-12-10";

/// The allow-list: `file | key | word | reason`, one per line, `#` for a comment.
const ALLOW: &str = include_str!("german_formal_allow.txt");

/// The Rust files whose shipped German string literals are read, relative to the workspace.
static RUST_TABLES: &[&str] = &[
    "libs/cloud-kit/src/user_errors.rs",
    "libs/cloud-kit/src/token/refresh.rs",
];

/// The du forms: the pronoun and its possessives, the plural euch / euer. Compared in lower case.
static PRONOUNS: &[&str] = &[
    "du", "dich", "dir", "dein", "deine", "deinen", "deinem", "deiner", "deines", "deins",
    "euch", "euer", "eure", "euren", "eurem", "eurer", "eures",
];

/// Stems of the du-imperative, a short list: the verbs a German interface says to a person. They
/// count when they stand at the start of a clause. A word that is mostly a noun or an adjective
/// ("Klick", "Sperre", "Hilfe", "Ruf", "Sichere Notiz") is not here.
static IMPERATIVES: &[&str] = &[
    "gib", "lies", "sieh", "nimm", "wähle", "klicke", "tippe", "öffne", "lade", "prüfe",
    "speichere", "lösche", "füge", "gehe", "geh", "starte", "schließe", "melde", "verbinde",
    "frag", "warte", "versuche", "drücke", "halte", "zieh", "ziehe", "lass", "beende", "setze",
    "wechsle", "aktiviere", "bestätige", "schau", "schreibe", "schreib", "trage", "bearbeite",
    "nutze", "verwende", "kopiere", "wiederhole", "erstelle", "lege", "entferne", "scanne",
    "sende", "schicke", "entsperre", "aktualisiere", "beachte", "achte", "vergiss", "erlaube",
    "richte", "mach", "mache", "installiere", "zeichne", "zeige", "sage", "sortiere", "komm",
    "rufe", "vergleiche", "markiere", "verlasse", "nenne", "importiere", "exportiere",
    "probiere", "antworte", "ändere", "stoppe", "benenne", "verschiebe", "ergänze",
    "kontaktiere", "sprich", "bleib", "bleibe", "vermeide", "notiere", "deaktiviere", "schalte",
];

/// Words after which an imperative starts a new clause ("und klicke", "dann öffne").
static CONJUNCTIONS: &[&str] = &[
    "und", "oder", "aber", "dann", "doch", "bitte", "einfach", "zuerst", "erst", "danach",
    "sonst", "anschließend", "nun",
];

/// A mark that ends a clause.
static CLAUSE_MARKS: &[char] = &['.', '!', '?', ':', ';', '(', ',', '–', '—', '…'];

/// German function words that tell a Rust string literal is German text.
static GERMAN_WORDS: &[&str] = &[
    "und", "oder", "der", "die", "das", "ist", "nicht", "wurde", "mit", "für", "zu", "auf", "noch",
    "wieder", "sie", "ihr", "ihre", "ihren", "ihrem", "ihrer", "ihres", "ihnen", "du", "dein",
    "deine", "wurden", "eine", "gibt", "sind", "wird", "kann", "haben",
];

/// What a placeable (`{ ... }`) leaves in a text: a mark that is no letter.
const PLACE: char = '\u{1}';

/// One finding: a form of address that is not formal.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    /// The file, relative to the workspace.
    file: String,
    /// The Fluent key (an attribute: the key of its message), or the start of a Rust string.
    key: String,
    /// The line of the file (from 1); 0 for a Rust string, whose key says where it is.
    line: usize,
    /// The word as written.
    word: String,
    /// "pronoun" or "imperative".
    kind: &'static str,
}

/// One line of the allow-list.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Allowed {
    file: String,
    key: String,
    word: String,
    why: String,
}

/// A value line with its placeables, selector header and variant marker taken out.
fn blank(v: &str) -> String {
    let chars: Vec<char> = v.chars().collect();
    let n = chars.len();
    let mut out = String::new();
    let mut i = 0;
    while i < n {
        let c = chars[i];
        if c == '{' {
            let mut depth = 1;
            let mut j = i + 1;
            while j < n && depth > 0 {
                if chars[j] == '{' {
                    depth += 1;
                } else if chars[j] == '}' {
                    depth -= 1;
                }
                j += 1;
            }
            out.push(PLACE);
            if depth > 0 {
                // A selector header ("{ $n ->") runs to the end of its line.
                break;
            }
            i = j;
            continue;
        }
        if c == '<' {
            // A tag of the site's catalogs (`<a n="docs">`, `</code>`, `<br>`) is no text.
            let close = chars[i + 1..].iter().position(|&x| x == '>');
            if let Some(k) = close {
                let inner: String = chars[i + 1..i + 1 + k].iter().collect();
                let tag = inner.starts_with(|x: char| x.is_ascii_lowercase() || x == '/')
                    && inner.chars().all(|x| x.is_ascii_lowercase() || " =\"/-_0-9".contains(x));
                if tag {
                    out.push(' ');
                    i += k + 2;
                    continue;
                }
            }
        }
        out.push(if c == '}' { ' ' } else { c });
        i += 1;
    }
    let mut s = out.trim_start().to_string();
    let star = s.strip_prefix('*').map(str::to_string);
    if let Some(t) = star {
        s = t;
    }
    if s.starts_with('[') {
        let rest = s.find(']').map(|k| s[k + 1..].trim_start().to_string());
        if let Some(t) = rest {
            s = t;
        }
    }
    s
}

/// The words (runs of letters) of `s` with their byte ranges.
fn words(s: &str) -> Vec<(&str, usize, usize)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in s.char_indices() {
        if c.is_alphabetic() {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(a) = start.take() {
            out.push((&s[a..i], a, i));
        }
    }
    if let Some(a) = start {
        out.push((&s[a..], a, s.len()));
    }
    out
}

/// Whether a blanked line is a status line: it ends in an ellipsis ("Warte auf die Position ...").
/// A status line speaks in the app's own voice, so a verb stem at its start is no imperative.
fn is_status(line: &str) -> bool {
    let t = line.trim_end();
    t.ends_with('…') || t.ends_with("...")
}

/// The informal forms of address in one blanked line: (word, kind).
fn flags(line: &str) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    let mut prev_end = 0usize;
    let mut prev_word: Option<&str> = None;
    let status = is_status(line);
    for (w, a, b) in words(line) {
        let sep = &line[prev_end..a];
        let lower = w.to_lowercase();
        if PRONOUNS.contains(&lower.as_str()) {
            out.push((w.to_string(), "pronoun"));
        } else if !status && IMPERATIVES.contains(&lower.as_str()) {
            let starts_clause = match prev_word {
                None => !sep.contains(PLACE),
                Some(p) => {
                    let last_mark = sep
                        .char_indices()
                        .filter(|&(_, c)| CLAUSE_MARKS.contains(&c))
                        .map(|(i, c)| i + c.len_utf8())
                        .last();
                    let after_mark = match last_mark {
                        Some(k) => !sep[k..].contains(PLACE),
                        None => false,
                    };
                    let prev_lower = p.to_lowercase();
                    after_mark || CONJUNCTIONS.contains(&prev_lower.as_str())
                }
            };
            if starts_clause {
                out.push((w.to_string(), "imperative"));
            }
        }
        prev_end = b;
        prev_word = Some(w);
    }
    out
}

/// The informal forms in a text of one or more lines (a Rust string literal or one FTL value).
fn check_text(file: &str, key: &str, line: usize, text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    for part in text.split('\n') {
        for (word, kind) in flags(&blank(part)) {
            hits.push(Hit {
                file: file.to_string(),
                key: key.to_string(),
                line,
                word,
                kind,
            });
        }
    }
    hits
}

/// Whether `s` is a name made of what a Fluent identifier is made of.
fn is_id(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let mut cs = s.chars();
    match cs.next() {
        Some(c) if c.is_ascii_alphabetic() => {}
        _ => return false,
    }
    cs.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The informal forms in the values of a `.ftl` text: keys and comments are not read.
fn check_ftl(file: &str, text: &str) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut key = String::new();
    for (i, l) in text.lines().enumerate() {
        if l.starts_with('#') || l.trim().is_empty() {
            continue;
        }
        let value: String = if l.starts_with(char::is_whitespace) {
            let attr = l
                .trim_start()
                .strip_prefix('.')
                .and_then(|r| r.split_once('='))
                .filter(|(name, _)| is_id(name.trim_end()));
            match attr {
                Some((_, v)) => v.to_string(),
                None => l.to_string(),
            }
        } else {
            match l.split_once('=') {
                Some((k, v)) if is_id(k.trim_end()) => {
                    key = k.trim_end().to_string();
                    v.to_string()
                }
                _ => l.to_string(),
            }
        };
        hits.extend(check_text(file, &key, i + 1, &value));
    }
    hits
}

/// Whether a Rust string literal is German text.
fn looks_german(s: &str) -> bool {
    if s.chars().any(|c| "äöüßÄÖÜ".contains(c)) {
        return true;
    }
    words(s)
        .iter()
        .any(|(w, _, _)| GERMAN_WORDS.contains(&w.to_lowercase().as_str()))
}

/// The informal forms in the German string literals of shipped Rust code.
fn check_rust(file: &str, src: &str) -> Vec<Hit> {
    let toks = without_tests(&lex(src));
    let mut hits = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if let Tok::Str(s) = t {
            let is_de_field = i >= 2 && toks[i - 1].is_punct(':') && toks[i - 2].is_ident("de");
            if is_de_field || looks_german(s.as_str()) {
                let key: String = s.chars().take(40).collect();
                hits.extend(check_text(file, &key, 0, s.as_str()));
            }
        }
    }
    hits
}

/// The allow-list as lines of `file | key | word | reason`.
fn parse_allow(text: &str) -> Result<Vec<Allowed>, String> {
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        let t = l.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = t.split('|').map(str::trim).collect();
        if parts.len() != 4 || parts.iter().any(|p| p.is_empty()) {
            return Err(format!(
                "allow-list line {}: want `file | key | word | reason`, all four filled: {t}",
                i + 1
            ));
        }
        out.push(Allowed {
            file: parts[0].to_string(),
            key: parts[1].to_string(),
            word: parts[2].to_string(),
            why: parts[3].to_string(),
        });
    }
    Ok(out)
}

/// What is wrong: each hit no allow-list line takes, each line that takes no hit.
fn judge(hits: &[Hit], allow: &[Allowed]) -> Vec<String> {
    let mut wrong = Vec::new();
    let mut used = vec![false; allow.len()];
    for h in hits {
        let taken = allow
            .iter()
            .position(|a| a.file == h.file && a.key == h.key && a.word == h.word);
        match taken {
            Some(i) => used[i] = true,
            None => wrong.push(format!(
                "{} {} (line {}): \"{}\" is {}",
                h.file,
                h.key,
                h.line,
                h.word,
                match h.kind {
                    "pronoun" => "an informal pronoun",
                    _ => "an informal imperative at the start of a clause",
                }
            )),
        }
    }
    for (i, a) in allow.iter().enumerate() {
        if !used[i] {
            wrong.push(format!(
                "unused allow-list line: {} | {} | {} (no such hit any more: delete it)",
                a.file, a.key, a.word
            ));
        }
        if a.why.chars().count() < 8 {
            wrong.push(format!("allow-list line {} | {} has no reason", a.file, a.key));
        }
    }
    wrong
}

/// The `resources/de.ftl` of every app and the German catalogs of the site (`doc/l10n/de/*.ftl`),
/// relative to `base`, in a stable order.
fn german_resources(base: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for root in ["apps", "libs", "examples"] {
        let dir = base.join(root);
        let dirs = fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        for d in dirs.flatten() {
            let rel = format!("{root}/{}/resources/de.ftl", d.file_name().to_string_lossy());
            if base.join(&rel).is_file() {
                out.push(rel);
            }
        }
    }
    out.extend(site_resources(base));
    out.sort();
    out
}

/// The German catalogs of the website, `doc/l10n/de/*.ftl`.
fn site_resources(base: &Path) -> Vec<String> {
    let dir = base.join("doc/l10n/de");
    let Ok(files) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<String> = files
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "ftl"))
        .map(|f| format!("doc/l10n/de/{}", f.file_name().to_string_lossy()))
        .collect();
    out.sort();
    out
}

/// Whether `doc/l10n/languages.toml` lists German as released: then its catalogs must be here.
fn german_site_is_released(base: &Path) -> bool {
    let text = fs::read_to_string(base.join("doc/l10n/languages.toml")).unwrap_or_default();
    text.split("[[language]]")
        .skip(1)
        .any(|block| block.contains("code = \"de\"") && block.contains("status = \"released\""))
}

/// Informal text, as it was before 2026-12-10: every case must be found.
#[test]
fn informal_text_is_found() {
    let planted: &[(&str, &str)] = &[
        ("a = Du hast { $count } Dateien", "Du"),
        ("a = Dein Konto ist gesperrt.", "Dein"),
        ("a = Das gehört dir.", "dir"),
        ("a = Wir erinnern dich daran.", "dich"),
        ("a = Das ist euer Raum.", "euer"),
        ("a = Gib deinen Namen ein.", "Gib"),
        ("a = Gib deinen Namen ein.", "deinen"),
        ("a = Wo ist euer Ordner?", "euer"),
        ("a = Öffne die Datei.", "Öffne"),
        ("a = Wähle ein Laufwerk und klicke auf OK.", "klicke"),
        ("a = Nichts gefunden. Versuche es noch einmal.", "Versuche"),
        ("a = Sichern: Speichere deine Änderungen.", "Speichere"),
        ("a =\n    Gib das Passwort ein.", "Gib"),
        ("a =\n    { $n ->\n        [one] Du hast eine Datei\n       *[other] Du hast { $n } Dateien\n    }", "Du"),
        ("a = Name\n    .title = Deine Änderungen", "Deine"),
        ("a = Fertig, dann schließe das Fenster.", "schließe"),
        ("a = Menü: Gehe zu Heute", "Gehe"),
    ];
    for (ftl, word) in planted {
        let hits = check_ftl("x.ftl", ftl);
        assert!(
            hits.iter().any(|h| h.word == *word),
            "not found: {ftl:?} (wanted {word:?}, got {hits:?})"
        );
    }
}

/// Formal text, and the words that look like informal ones and are none: none may be found.
#[test]
fn formal_text_is_clean() {
    let clean: &[&str] = &[
        "a = Sie haben { $count } Dateien",
        "a = Ihr Konto ist gesperrt.",
        "a = Das gehört Ihnen.",
        "a = Öffnen Sie die Datei.",
        "a = Wählen Sie ein Laufwerk und klicken Sie auf OK.",
        "a = Versuchen Sie es noch einmal.",
        // A noun that is spelled like an imperative: "Klick", "Sperre", "Hilfe", "Lade".
        "a = Klick zum Wechseln",
        "a = Die Sperre endet morgen. Hilfe finden Sie im Menü.",
        // A placeable is no word of the text; a key is no text; a comment is no text.
        "a = Ordner { $dir } geöffnet",
        "du-dein-dir = Ordner",
        "# Du bist hier ein Kommentar.\na = Ordner",
        // A selector: its header and its variant marks are read as nothing.
        "a =\n    { $n ->\n        [one] Sie haben eine Datei\n       *[other] Sie haben { $n } Dateien\n    }",
        // An infinitive or a noun as a label.
        "a = Öffnen",
        "a = Datei speichern",
        // A verb form that is no clause start: "gehe" after a pronoun is the speaker's own.
        "a = Wenn ich gehe, schließt sich das Fenster.",
        // Class 1: an action label is the infinitive or a noun, never an imperative.
        "a = Datei öffnen",
        "a = Zu Zeile gehen",
        "a = Gehen zu",
        "a = Zu Heute gehen",
        "a = Speichern",
        "a = Sortieren nach",
        // Class 2: a status line is the app's voice and ends in an ellipsis; it has no pronoun.
        "a = Warte auf die Position …",
        "a = Suche ...",
        "a = Indiziere Code ...",
        "a = Verbinde …",
        "a = Rufe an ...",
        "a = Importiere { $count } Kontakte …",
        "a =\n    { $n ->\n        [one] Sende 1 Datei ...\n       *[other] Sende { $n } Dateien ...\n    }",
        // Class 3: an impersonal message, a fact and the bare infinitive as the next step.
        "a = Datei nicht gefunden. Adresse prüfen.",
        "a = Speicher voll. Platz schaffen oder den Tarif wechseln.",
        "a = Zu viele Versuche aus diesem Netzwerk. In ein paar Minuten noch einmal versuchen.",
        // Class 4: a dialog that talks to the person says Sie.
        "a = Möchten Sie die Änderungen speichern?",
        "a = Haben Sie den Ton gehört?",
        // A plural or third-person ihr is not an informal pronoun the gate can tell apart.
        "a = Telefone nutzen ihr eigenes GPS.",
        "a = Auf ihr läuft AzPageProxy.",
    ];
    for ftl in clean {
        let hits = check_ftl("x.ftl", ftl);
        assert!(hits.is_empty(), "found in formal text {ftl:?}: {hits:?}");
    }
}

/// A status line passes, the same words as a sentence that talks to the person do not.
#[test]
fn a_status_line_is_the_app_voice_and_an_imperative_sentence_is_not() {
    assert!(check_ftl("x.ftl", "a = Warte auf die Position …").is_empty());
    assert!(check_ftl("x.ftl", "a = Warte auf die Position ...").is_empty());
    assert!(check_ftl("x.ftl", "a = Warte auf die Position").iter().any(|h| h.word == "Warte"));
    // A pronoun is found in a status line too: the status voice has none.
    let with_pronoun = check_ftl("x.ftl", "a = Warte auf deine Bestätigung …");
    assert_eq!(with_pronoun.len(), 1, "{with_pronoun:?}");
    assert_eq!(with_pronoun[0].word, "deine");
    assert_eq!(with_pronoun[0].kind, "pronoun");
    // "Gib deinen Namen ein." is found twice: the imperative and the pronoun.
    let hits = check_ftl("x.ftl", "a = Gib deinen Namen ein.");
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits.iter().any(|h| h.word == "Gib" && h.kind == "imperative"));
    assert!(hits.iter().any(|h| h.word == "deinen" && h.kind == "pronoun"));
    // An imperative before the ellipsis is a status only when the ellipsis ends the line.
    assert!(!check_ftl("x.ftl", "a = Öffne die Datei … dann weiter.").is_empty());
}

/// The key and the attribute name are never read, the value of an attribute is.
#[test]
fn keys_and_attributes_are_read_as_they_are() {
    let hits = check_ftl("x.ftl", "dir = Ordner\n    .gib = Ihr Ordner\n");
    assert!(hits.is_empty(), "{hits:?}");
    let hits = check_ftl("x.ftl", "dir = Ordner\n    .gib = Gib den Ordner an.\n");
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(hits[0].key, "dir");
    assert_eq!(hits[0].line, 2);
}

/// A German string in Rust is read; an English one and a test item are not.
#[test]
fn german_rust_strings_are_read() {
    let src = r#"
        pub static ROW: Row = Row {
            en: "Your paid period has ended. Open the drive and renew it.",
            de: "Dein bezahlter Zeitraum ist abgelaufen.",
        };
        pub static OK: Row = Row {
            en: "Sign in again.",
            de: "Melden Sie sich erneut an.",
        };
        pub static BARE: Row = Row {
            en: "Enter the code.",
            de: "Gib den Code ein.",
        };
        #[cfg(test)]
        mod tests {
            fn t() { let _ = "Versuche es noch einmal und öffne die Datei."; }
        }
    "#;
    let hits = check_rust("x.rs", src);
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert_eq!(hits[0].word, "Dein");
    assert!(hits[0].key.starts_with("Dein bezahlter"), "{hits:?}");
    // "Gib den Code ein." has no umlaut and no function word: it is read as a `de:` field.
    assert_eq!(hits[1].word, "Gib");
}

/// The allow-list takes a hit by file, key and word; a stale line and a bare line fail.
#[test]
fn the_allow_list_takes_what_it_names_and_nothing_else() {
    let hits = check_ftl("x.ftl", "k = Warte auf die Position");
    assert_eq!(hits.len(), 1, "{hits:?}");
    let allow = parse_allow("x.ftl | k | Warte | a status without an ellipsis, in the app voice").unwrap();
    assert!(judge(&hits, &allow).is_empty());
    // Another key of the same file is not taken.
    let other = check_ftl("x.ftl", "k2 = Warte auf die Position");
    assert_eq!(judge(&other, &allow).len(), 2, "one hit left over, one line unused");
    // A line no hit uses is wrong.
    assert_eq!(judge(&[], &allow).len(), 1);
    // A line with no reason does not parse; a short reason is wrong.
    assert!(parse_allow("x.ftl | k | Warte |").is_err());
    assert!(parse_allow("x.ftl | k | Warte").is_err());
    let short = parse_allow("x.ftl | k | Warte | ok").unwrap();
    assert_eq!(judge(&hits, &short).len(), 1);
    // Comments and blank lines are skipped.
    assert_eq!(parse_allow("# a comment\n\n").unwrap().len(), 0);
}

/// The allow-list is well-formed, and every line names a file that exists.
#[test]
fn the_allow_list_names_real_files() {
    let allow = parse_allow(ALLOW).unwrap_or_else(|e| panic!("{RULE}: {e}"));
    let base = workspace();
    for a in &allow {
        assert!(
            base.join(&a.file).is_file(),
            "{RULE}: the allow-list names {} and there is no such file",
            a.file
        );
    }
}

/// The catalogs of the site carry inline markup and variables: the markup is no text, the text is read.
#[test]
fn site_values_with_markup_are_read_as_text() {
    let informal = "shell-open = Öffne die <a n=\"docs\">Dokumentation</a> von { -azul }\n";
    let hits = check_ftl("doc/l10n/de/shell.ftl", informal);
    assert!(hits.iter().any(|h| h.word == "Öffne" && h.kind == "imperative"), "{hits:?}");
    let formal = "shell-open = Öffnen Sie die <a n=\"docs\">Dokumentation</a> von { -azul }\n\
                  shell-code = Rufen Sie <code>azul-doc</code> auf, wenn { $n } Dateien fehlen\n\
                  shell-tag = Das Wort <em>dein</em> ist hier ein Beispiel\n";
    let hits = check_ftl("doc/l10n/de/shell.ftl", formal);
    assert_eq!(hits.iter().map(|h| h.word.as_str()).collect::<Vec<_>>(), vec!["dein"], "{hits:?}");
}

/// The text of the tree: every app's German resources and the German tables in Rust.
#[test]
fn german_text_of_the_tree_is_formal() {
    let base = workspace();
    let resources = german_resources(&base);
    assert!(
        resources.len() >= 30,
        "{RULE}: only {} resources/de.ftl found - did the layout move?",
        resources.len()
    );
    if german_site_is_released(&base) {
        assert!(
            !site_resources(&base).is_empty(),
            "{RULE}: German is released in doc/l10n/languages.toml and doc/l10n/de/ has no .ftl file"
        );
    }
    let mut hits = Vec::new();
    for rel in &resources {
        let text =
            fs::read_to_string(base.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        hits.extend(check_ftl(rel, &text));
    }
    for rel in RUST_TABLES {
        let src = fs::read_to_string(base.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        hits.extend(check_rust(rel, &src));
    }
    let allow = parse_allow(ALLOW).unwrap_or_else(|e| panic!("{RULE}: {e}"));
    let wrong = judge(&hits, &allow);
    assert!(
        wrong.is_empty(),
        "{RULE}\n{}\n({} German files read)",
        wrong.join("\n"),
        resources.len() + RUST_TABLES.len()
    );
}
