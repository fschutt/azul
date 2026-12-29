//! What the site says of the apps, compared with the words that the apps have today.
//!
//! A page of the documentation says: press "Add runner". The button has its words from `apps/workspace/resources/en.ftl`. When the
//! button is renamed there, the page still says the old words, and a reader looks for a button that is gone. These tests look up every
//! quoted text of the pages in the word files of the apps and name each one that is in none of them.
//!
//! So a text in quotes is a text that an app shows. An example that a person types, a file name or the button of another company goes
//! in backticks: the domain `example.com`, the template `Edit zone DNS` of Cloudflare. A label without quotes (press Next) is not
//! compared, and a label counts as shown as long as it stands in the word file, also when no page of the app uses it any more.

use std::{
    collections::BTreeSet,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use fluent_syntax::{
    ast::{Entry, Expression, InlineExpression, Pattern, PatternElement},
    parser,
};

use crate::l10n::{catalog::Catalog, message::plain_text};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

/// Stands for a variable of a text while its pieces are put together: `{ $count } open points` is this character and ` open points`.
const VARIABLE: char = '\u{0}';

/// The words as they are compared: one kind of quotes, one space between two words, and no stop at the end. `Upgrade…` in the app and
/// "Upgrade" on the page are the same button.
fn plain(text: &str) -> String {
    let one_kind: String = text.chars().map(|c| if matches!(c, '“' | '”' | '„' | '’' | '"') { '\'' } else { c }).collect();
    let words = one_kind.split_whitespace().collect::<Vec<_>>().join(" ");
    words.trim_end_matches(['.', '…', ':', '?', '!', ' ']).to_string()
}

/// The most words that a variable of a text stands for: `Open { $name }` is "Open Mail" or "Open the mail server". With any number of
/// words `Pay { $amount }` would be the label of every quoted sentence that begins with Pay.
const WORDS_OF_A_VARIABLE: usize = 3;

/// One text of an app: `azworkspace-runners-add` of `workspace`.
struct Label {
    app: String,
    /// The app and the key.
    key: String,
    /// The text between its variables, in order: `until { $date }` is `until ` and an empty piece.
    pieces: Vec<String>,
}

impl Label {
    fn has_variables(&self) -> bool {
        self.pieces.len() > 1
    }

    /// Whether the app can show `words` with this text: `until 10 Mar` for `until { $date }`.
    fn shows(&self, words: &str) -> bool {
        self.pieces.split_first().is_some_and(|(first, others)| words.strip_prefix(first.as_str()).is_some_and(|tail| continues(tail, others)))
    }
}

/// Whether `words` is a variable, then the first of `pieces`, then a variable, then the next piece, up to the last one. A variable is
/// one to [`WORDS_OF_A_VARIABLE`] words.
fn continues(words: &str, pieces: &[String]) -> bool {
    let Some((piece, others)) = pieces.split_first() else { return words.is_empty() };
    words.match_indices(piece.as_str()).any(|(at, _)| {
        let tail = &words[at + piece.len()..];
        (1..=WORDS_OF_A_VARIABLE).contains(&words[..at].split_whitespace().count()) && if others.is_empty() { tail.is_empty() } else { continues(tail, others) }
    })
}

/// The texts of a message, one for each case of a select: `1 open point` and `{ $count } open points`.
fn texts_of(pattern: &Pattern<&str>) -> Vec<String> {
    let mut texts = vec![String::new()];
    for element in &pattern.elements {
        let cases = match element {
            PatternElement::TextElement { value } => vec![(*value).to_string()],
            PatternElement::Placeable { expression: Expression::Select { variants, .. } } => variants.iter().flat_map(|case| texts_of(&case.value)).collect(),
            PatternElement::Placeable { expression: Expression::Inline(InlineExpression::StringLiteral { value } | InlineExpression::NumberLiteral { value }) } => vec![(*value).to_string()],
            PatternElement::Placeable { expression: Expression::Inline(_) } => vec![VARIABLE.to_string()],
        };
        texts = texts.iter().flat_map(|before| cases.iter().map(move |case| format!("{before}{case}"))).collect();
    }
    texts
}

/// The texts of the file `text` of `app`, and what a text has in quotes itself: `Add task: "Pay rent tomorrow"` shows the example too.
/// A text that begins and ends with a variable (`{ $used } of { $all }`) could be a part of any sentence, so it is left out.
fn labels_of(app: &str, text: &str) -> Vec<Label> {
    let resource = parser::parse(text).unwrap_or_else(|(read, _)| read);
    let mut out = Vec::new();
    for entry in &resource.body {
        let Entry::Message(message) = entry else { continue };
        let Some(value) = &message.value else { continue };
        for one in texts_of(value) {
            let inside = [("\"", "\""), ("“", "”"), ("„", "“")].into_iter().flat_map(|(open, close)| between(&one, open, close, Unclosed::Skipped));
            for words in inside.chain([one.as_str()]) {
                let pieces: Vec<String> = plain(words).split(VARIABLE).map(str::to_string).collect();
                if pieces.first().into_iter().chain(pieces.last()).any(|piece| piece.chars().any(char::is_alphanumeric)) {
                    out.push(Label { app: app.to_string(), key: format!("{app}: {}", message.id.name), pieces });
                }
            }
        }
    }
    out
}

/// The words of all apps in one language, with those of the shared libraries, which every app shows.
struct Labels {
    apps: Vec<Label>,
    shared: Vec<Label>,
}

impl Labels {
    fn read(language: &str) -> Labels {
        let of = |folder: &str| {
            let mut names: Vec<_> = fs::read_dir(root().join(folder)).unwrap().filter_map(Result::ok).map(|entry| entry.path()).collect();
            names.sort();
            let read = |path: PathBuf| {
                let text = fs::read_to_string(path.join("resources").join(format!("{language}.ftl"))).ok()?;
                Some(labels_of(path.file_name()?.to_str()?, &text))
            };
            names.into_iter().filter_map(read).flatten().collect::<Vec<_>>()
        };
        let labels = Labels { apps: of("apps"), shared: of("libs") };
        assert!(labels.apps.len() > 1000 && !labels.shared.is_empty(), "{language}: {} texts of apps", labels.apps.len());
        labels
    }

    /// The texts with which `app`, or any app for `None`, shows `words`.
    fn that_show<'a>(&'a self, app: Option<&'a str>, words: &str) -> impl Iterator<Item = &'a Label> + 'a {
        let words = plain(words);
        self.apps.iter().filter(move |label| app.is_none_or(|app| label.app == app)).chain(&self.shared).filter(move |label| label.shows(&words))
    }

    fn know(&self, app: Option<&str>, words: &str) -> bool {
        self.that_show(app, words).next().is_some()
    }
}

/// What a quote is that its line does not close.
#[derive(Clone, Copy)]
enum Unclosed {
    /// A text up to the end of the line. On a page, so that a label which is broken over two lines is named as a text that no app has.
    ToTheEnd,
    /// Left out. In the word files: “ opens a quote in English and closes one in German, `„Miete“ zahlen` has no quote “ zahlen”.
    Skipped,
}

/// The texts of `line` between `open` and `close`.
fn between<'a>(line: &'a str, open: &str, close: &str, unclosed: Unclosed) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some((_, after)) = rest.split_once(open) {
        let (inside, tail) = match (after.split_once(close), unclosed) {
            (Some(found), _) => found,
            (None, Unclosed::ToTheEnd) => (after, ""),
            (None, Unclosed::Skipped) => break,
        };
        out.push(inside);
        rest = tail;
    }
    out
}

/// The quoted texts of a page with their lines. What is code, a block or a text in backticks, is left out.
fn quoted_of_page(text: &str, marks: &[(&str, &str)]) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut in_code = false;
    for (at, line) in text.lines().enumerate() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
        } else if !in_code {
            let words: String = line.split('`').step_by(2).collect::<Vec<_>>().join("`");
            out.extend(marks.iter().flat_map(|(open, close)| between(&words, open, close, Unclosed::ToTheEnd)).map(|quoted| (at + 1, quoted.to_string())));
        }
    }
    out
}

/// The pages of the documentation: the path from `doc/`, and the app when the page is about one app. The pages in
/// `docs_pages/workspace` and `workspace_docs` are about `apps/workspace`.
fn pages() -> Vec<(String, Option<String>)> {
    let doc = root().join("doc");
    let about = |name: &str| root().join("apps").join(name).is_dir().then(|| name.to_string());
    let names = |folder: &Path| {
        let mut names: Vec<String> = fs::read_dir(folder).unwrap().filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect();
        names.sort();
        names
    };
    let mut out = Vec::new();
    for folder in names(&doc.join("docs_pages")) {
        if !doc.join("docs_pages").join(&folder).is_dir() {
            continue;
        }
        let pages = names(&doc.join("docs_pages").join(&folder)).into_iter().filter(|name| name.ends_with(".md"));
        out.extend(pages.map(|page| (format!("docs_pages/{folder}/{page}"), about(&folder))));
    }
    for folder in names(&doc) {
        if let Some(product) = folder.strip_suffix("_docs").filter(|_| doc.join(&folder).join("docs.md").is_file()) {
            out.push((format!("{folder}/docs.md"), about(product)));
        }
    }
    out
}

#[test]
fn a_quoted_text_of_the_documentation_is_a_text_of_the_app() {
    let (english, german) = (Labels::read("en"), Labels::read("de"));
    let pages = pages();
    assert!(pages.iter().filter(|(_, app)| app.is_some()).count() > 10, "the pages about AzWorkspace are found");
    let (mut seen, mut gone) = (0, String::new());
    for (path, app) in &pages {
        let text = fs::read_to_string(root().join("doc").join(path)).unwrap();
        let (labels, file, mut marks) = if path.ends_with(".de.md") { (&german, "de.ftl", vec![("„", "“")]) } else { (&english, "en.ftl", vec![("\"", "\"")]) };
        // the documentation of an app on one page has its buttons in bold
        if app.is_some() && path.ends_with("_docs/docs.md") {
            marks.push(("**", "**"));
        }
        for (line, quoted) in quoted_of_page(&text, &marks) {
            seen += 1;
            if !labels.know(app.as_deref(), &quoted) {
                let whose = app.as_ref().map_or_else(|| "of any app".to_string(), |app| format!("of apps/{app}"));
                writeln!(gone, "doc/{path}:{line}: \"{quoted}\" is in no resources/{file} {whose}").unwrap();
            }
        }
    }
    assert!(seen > 200, "{seen} quoted texts");
    assert!(gone.is_empty(), "\n{gone}The button was renamed: write its new words. An example or a word of another program goes in backticks.");
}

/// The words of the English text that belongs to a German label are looked for without their case: "the settings page" for "Settings".
fn has_the_english(labels: &[&Label], german: &[&str], english_text: &str) -> bool {
    let text = plain(english_text).to_lowercase();
    labels.iter().any(|label| german.contains(&label.key.as_str()) && label.pieces.iter().all(|piece| text.contains(piece.trim().to_lowercase().as_str())))
}

#[test]
fn a_quoted_text_of_the_german_site_is_a_text_of_the_app_in_both_languages() {
    let (english, german) = (Labels::read("en"), Labels::read("de"));
    let texts = |language: &str| Catalog::load_dir(language, &root().join("doc").join("l10n").join(language)).unwrap();
    let (site_english, site_german) = (texts("en"), texts("de"));
    let all_english: Vec<&Label> = english.apps.iter().chain(&english.shared).collect();
    let (mut seen, mut wrong) = (BTreeSet::new(), String::new());
    for (key, message) in &site_german.messages {
        let text = plain_text(&message.parts);
        let beside = site_english.message(key).map(|message| plain_text(&message.parts)).unwrap_or_default();
        for quoted in between(&text, "„", "“", Unclosed::ToTheEnd) {
            seen.insert((key, quoted.to_string()));
            let keys: Vec<&Label> = german.that_show(None, quoted).collect();
            let fixed: Vec<&str> = keys.iter().filter(|label| !label.has_variables()).map(|label| label.key.as_str()).collect();
            if keys.is_empty() {
                writeln!(wrong, "doc/l10n/de/{}.ftl: {key}: „{quoted}“ is in no resources/de.ftl of an app", message.area).unwrap();
            } else if !fixed.is_empty() && !beside.is_empty() && !has_the_english(&all_english, &fixed, &beside) {
                writeln!(wrong, "doc/l10n/en/{}.ftl: {key}: „{quoted}“ is {} in German, and the English text has other words than its en.ftl: {beside}", message.area, fixed.join(", ")).unwrap();
            }
        }
    }
    assert!(seen.len() > 40, "{} quoted texts", seen.len());
    assert!(wrong.is_empty(), "\n{wrong}The label was renamed: write its new words in the source of the English text and in doc/l10n/de/. A name that is no label stands without quotes.");
}

#[test]
fn a_label_shows_its_words_with_any_value_of_its_variables() {
    let labels = labels_of(
        "drive",
        "until = until { $date }\nmore = Upgrade…\nboth = { $name }: { $why }\ncopied = { $done } of { $all } files are copied.\nused = { $used } of { $all }\npay = Pay { $amount }\nadd = Add task: “Pay rent tomorrow 9am #home”\nrent = „Miete“ zahlen\npoints = { $count ->\n    [one] 1 open point\n   *[other] { $count } open points\n}\n",
    );
    let shows = |words: &str| labels.iter().filter(|label| label.shows(&plain(words))).map(|label| label.key.as_str()).collect::<Vec<_>>();
    assert_eq!(shows("until 10 Mar"), ["drive: until"]);
    assert_eq!(shows("Upgrade"), ["drive: more"]);
    assert_eq!(shows("5 of 8 files are copied."), ["drive: copied"]);
    assert_eq!(shows("2 open points"), ["drive: points"]);
    assert_eq!(shows("1 open point"), ["drive: points"]);
    assert_eq!(shows("Pay 20 EUR"), ["drive: pay"]);
    assert_eq!(shows("Pay rent tomorrow 9am #home"), ["drive: add"]);
    assert_eq!(shows("Miete"), ["drive: rent"]);
    for other in ["until", "Until 10 Mar", "Upgrade now", "of 8 files are copied", "a: b", "open points", "The name of a server", "zahlen"] {
        assert_eq!(shows(other), Vec::<&str>::new(), "{other}");
    }
}

#[test]
fn a_quoted_text_is_read_with_its_line_and_code_is_left_out() {
    let page = "Press \"Add runner\", then \"Save\".\n```bash\necho \"no label\"\n```\nThe file `a \"b\" c` and **Bold**.\n";
    assert_eq!(quoted_of_page(page, &[("\"", "\"")]), [(1, "Add runner".to_string()), (1, "Save".to_string())]);
    assert_eq!(quoted_of_page(page, &[("**", "**")]), [(5, "Bold".to_string())]);
    assert_eq!(quoted_of_page("Press \"Add\nrunner\".\n", &[("\"", "\"")]), [(1, "Add".to_string()), (2, ".".to_string())]);
}
