//! Gate: the words of the website are keys of `doc/l10n/`, not English in the generators.
//!
//! The site is built by `azul-doc` (`doc/src/docgen`, `doc/src/marketing.rs`, `doc/src/dllgen/deploy.rs`) and
//! shown in seven languages. A text node, a `title`, an `aria-label`, an `alt` or a `placeholder` that is written
//! as English words in a literal of the generator is English in every language. This gate finds those literals:
//!
//! - `html-text`: `>Some English words<` inside a literal that holds a tag (`"<a>Download now</a>"`).
//! - `html-attr`: `aria-label="Close"`, `title="..."`, `alt="..."` and `placeholder="..."` with English words.
//! - `sentence`: a literal of at least three words that starts with a capital and ends in a full stop, a question
//!   mark or an exclamation mark, outside the messages of errors, logs and tests.
//! - `script text`: the same words in a string of the scripts of `doc/templates/*.js` (`'Copy'`, `'Search...'`).
//!
//! What is already a key is not found (`l10n::en("shell-skip")` returns a token and the literal is the key). Words
//! that have to stay English stand in the budget with their reason: the count of a file only goes down. A new
//! English literal in a generator fails the gate: make it a key of `doc/l10n/en/`, or, when it is not shown to a
//! reader of the site (a diagnostic, a name of a file), say so in the budget.
//!
//! Test code is not read (`#[cfg(test)]` items and `#[test]` functions are blanked, `*_test.rs` files are not in
//! the module tree of a shipped build).

use azul_srcgate::{files, hits, self_test, workspace, Allow, Budget, Hit, Located, Orphans, Root, Rule, Tok};

/// The crate that builds the site. Only the files listed in [`READ`] are read.
const ROOTS: &[Root] = &[Root {
    dir: "doc/src",
    min_files: 100,
}];

/// The files and folders (a trailing `/`) of the generators of the site.
static READ: &[&str] = &["doc/src/docgen/", "doc/src/marketing.rs", "doc/src/dllgen/deploy.rs"];

/// Where English words stand in these literals, and why. The counts are exact: one more is a new English literal in a
/// generator, one fewer is a count that went down and is lowered here. `scripts/l10n_budget.py` writes this block from
/// the output of a failing run of this test.
// budget:begin
static BUDGET: &[Allow] = &[
    Allow::exactly("doc/src/dllgen/deploy.rs", "html-text", 4, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/agentic.rs", "html-text", 2, "a file for language models, English"),
    Allow::exactly("doc/src/docgen/agentic.rs", "sentence", 1, "a file for language models, English"),
    Allow::exactly("doc/src/docgen/apidocs.rs", "html-attr", 3, "the API reference stays English (D track)"),
    Allow::exactly("doc/src/docgen/apidocs.rs", "html-text", 11, "the API reference stays English (D track)"),
    Allow::exactly("doc/src/docgen/app_copy.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/apps.rs", "html-text", 9, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/blog.rs", "html-text", 3, "the blog is locked text, English with lang=en (D track)"),
    Allow::exactly("doc/src/docgen/donate.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/donate.rs", "sentence", 6, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/embed.rs", "html-text", 7, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/embed.rs", "sentence", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/example_block.rs", "html-attr", 2, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/example_block.rs", "html-text", 3, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/guide.rs", "html-text", 6, "the guide is locked text, English with lang=en (D track)"),
    Allow::exactly("doc/src/docgen/mod.rs", "html-attr", 3, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/mod.rs", "html-text", 4, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/notify.rs", "sentence", 7, "the sign-up and its consent text stay English with lang=en"),
    Allow::exactly("doc/src/docgen/orb.rs", "html-attr", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/product_docs.rs", "html-attr", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/sharedot_hero.rs", "sentence", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/site_nav.rs", "html-attr", 2, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/site_nav.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/storage_pages/docs.rs", "html-text", 2, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/storage_pages/docs.rs", "sentence", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/storage_pages/downloads.rs", "html-attr", 2, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/storage_pages/mod.rs", "html-attr", 2, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/storage_pages/mod.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/sync_sdk/lang/native.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/sync_sdk/parse.rs", "html-text", 2, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/tool_pages.rs", "html-text", 2, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/catalog.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/catalog.rs", "sentence", 3, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/def.rs", "html-text", 7, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/mod.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/page.rs", "html-attr", 5, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/page.rs", "html-text", 7, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/page.rs", "sentence", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/docgen/widgets/render.rs", "html-text", 1, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/src/marketing.rs", "html-text", 3, "not extracted yet: its page is English until it is"),
    Allow::exactly("doc/templates/api-lang.js", "script text", 67, "scripts of the API reference, English (D track)"),
    Allow::exactly("doc/templates/api-nav.js", "script text", 1, "scripts of the API reference, English (D track)"),
    Allow::exactly("doc/templates/azul-review.js", "script text", 12, "script text of a page that is not extracted yet"),
    Allow::exactly("doc/templates/azul-search.js", "script text", 16, "script text of a page that is not extracted yet"),
    Allow::exactly("doc/templates/copy-button.js", "script text", 3, "script text of a page that is not extracted yet"),
    Allow::exactly("doc/templates/docs-widgets.js", "script text", 7, "script text of a page that is not extracted yet"),
    Allow::exactly("doc/templates/embed.js", "script text", 1, "script text of a page that is not extracted yet"),
    Allow::exactly("doc/templates/example-blocks.js", "script text", 5, "script text of a page that is not extracted yet"),
    Allow::exactly("doc/templates/notify.js", "script text", 4, "the sign-up and its consent text stay English with lang=en"),
    Allow::exactly("doc/templates/site-nav.js", "script text", 19, "script text of a page that is not extracted yet"),
];
// budget:end

/// The macros whose text is for the person who builds the site, not for a reader of it.
static DIAGNOSTIC_MACROS: &[&str] = &[
    "anyhow",
    "bail",
    "ensure",
    "panic",
    "println",
    "eprintln",
    "print",
    "eprint",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "unreachable",
    "todo",
    "unimplemented",
];

/// The methods whose text is a diagnostic: `.expect("..")`, `.context("..")`.
static DIAGNOSTIC_METHODS: &[&str] = &["expect", "expect_err", "context", "with_context"];

/// The letter runs of `text` outside `{...}` placeholders (and outside `<...>` tags, when `tags`).
fn runs_outside(text: &str, tags: bool) -> Vec<String> {
    let mut outside = String::new();
    let (mut brace, mut angle) = (0usize, false);
    for c in text.chars() {
        match c {
            '{' => brace += 1,
            '}' => brace = brace.saturating_sub(1),
            '<' if tags => angle = true,
            '>' if tags && angle => angle = false,
            _ if brace == 0 && !angle => outside.push(c),
            _ => {}
        }
    }
    outside.split(|c: char| !c.is_ascii_alphabetic()).filter(|r| !r.is_empty()).map(str::to_string).collect()
}

/// Whether `text` is English words a reader would see: a run of three letters or more, that is no key (a key is
/// lowercase words joined by dashes), no path, no CSS length, no code.
fn says_english(text: &str) -> bool {
    let t = text.trim();
    if t.is_empty() || t.contains('/') || t.contains("::") || t.starts_with("http") {
        return false;
    }
    let key = t.split('-').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    if key && t.contains('-') {
        return false;
    }
    // a single lowercase word is an identifier, a class, a unit or a tag name
    if !t.contains(' ') && t.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.') {
        return false;
    }
    runs_outside(t, true).iter().any(|r| r.len() >= 3) && t.chars().any(|c| c.is_ascii_alphabetic())
}

/// The text nodes of a literal that holds markup: what stands after the end of a tag up to the next `<` or the
/// end of the literal, and what stands before a first closing tag (`"Download</a>"`) or after a leading `>`.
fn text_nodes(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    if let Some(p) = s.find('<') {
        if s[p..].starts_with("</") && p > 0 {
            out.push(&s[..p]);
        }
    }
    if let Some(rest) = s.strip_prefix('>') {
        out.push(&rest[..rest.find('<').unwrap_or(rest.len())]);
    }
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'<' && b.get(i + 1).is_some_and(|c| c.is_ascii_alphabetic() || *c == b'/') {
            // the end of the tag, a quoted attribute value respected
            let (mut j, mut quote) = (i + 1, 0u8);
            while j < b.len() {
                match (quote, b[j]) {
                    (0, b'"' | b'\'') => quote = b[j],
                    (q, c) if q != 0 && c == q => quote = 0,
                    (0, b'>') => break,
                    _ => {}
                }
                j += 1;
            }
            if j >= b.len() {
                // the tag goes on in the next literal
                break;
            }
            let start = j + 1;
            let end = s[start..].find('<').map_or(s.len(), |k| start + k);
            if end > start {
                out.push(&s[start..end]);
            }
            i = end;
        } else {
            i += 1;
        }
    }
    out
}

/// The values of the attributes `names` in a literal of markup, written `name="value"` or `name='value'`.
fn attr_values<'a>(s: &'a str, names: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    for name in names {
        let mut from = 0;
        while let Some(at) = s[from..].find(name) {
            let start = from + at;
            let end = start + name.len();
            from = end;
            let boundary = start == 0 || s[..start].ends_with([' ', '\t', '\n', '<']);
            if !boundary || !s[end..].starts_with('=') {
                continue;
            }
            let Some(q) = s[end + 1..].chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            let body = &s[end + 2..];
            if let Some(close) = body.find(q) {
                out.push(&body[..close]);
            }
        }
    }
    out
}

/// `s` with every `{...}` placeholder taken out.
fn without_placeholders(s: &str) -> String {
    let (mut out, mut depth) = (String::new(), 0usize);
    for c in s.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// Whether a literal is a sentence of English: three words or more, a capital first, a stop last.
fn is_sentence(s: &str) -> bool {
    let t = without_placeholders(s);
    let t = t.trim();
    let words = t.split_whitespace().filter(|w| w.chars().any(|c| c.is_ascii_alphabetic())).count();
    let starts = s.trim().chars().next().is_some_and(|c| c.is_ascii_uppercase());
    let ends = t.ends_with(['.', '?', '!']) && !t.ends_with("..");
    // markup, paths, code and format strings are no sentences
    words >= 3
        && starts
        && ends
        && !t.contains(['<', '/', '\\', '=', ';'])
        && !t.contains("::")
        && t.chars().filter(|c| c.is_ascii_alphabetic()).count() * 2 >= t.chars().count()
}

/// The indexes of the tokens that stand inside the arguments of a diagnostic: `anyhow!(..)`, `.expect(..)`.
fn diagnostic(t: &[Located]) -> Vec<bool> {
    let mut inside = vec![false; t.len()];
    let mut i = 0;
    while i < t.len() {
        let open = match &t[i].tok {
            Tok::Ident(name)
                if DIAGNOSTIC_MACROS.contains(&name.as_str())
                    && t.get(i + 1).is_some_and(|x| x.tok.is_punct('!'))
                    && t.get(i + 2).is_some_and(|x| matches!(x.tok, Tok::Punct('(' | '[' | '{'))) =>
            {
                Some(i + 2)
            }
            Tok::Ident(name)
                if DIAGNOSTIC_METHODS.contains(&name.as_str())
                    && i > 0
                    && t[i - 1].tok.is_punct('.')
                    && t.get(i + 1).is_some_and(|x| x.tok.is_punct('(')) =>
            {
                Some(i + 1)
            }
            _ => None,
        };
        let Some(open) = open else {
            i += 1;
            continue;
        };
        let mut depth = 0usize;
        let mut j = open;
        while j < t.len() {
            match t[j].tok {
                Tok::Punct('(' | '[' | '{') => depth += 1,
                Tok::Punct(')' | ']' | '}') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            inside[j] = true;
            j += 1;
        }
        i = open + 1;
    }
    inside
}

/// The lines of the string literals `is` accepts, outside diagnostics.
fn literals(is: impl Fn(&str) -> bool + 'static) -> impl Fn(&[Located]) -> Vec<usize> + 'static {
    move |t| {
        let inside = diagnostic(t);
        t.iter()
            .enumerate()
            .filter(|(i, x)| !inside[*i] && matches!(&x.tok, Tok::Str(s) if is(s)))
            .map(|(_, x)| x.line)
            .collect()
    }
}

fn html_text(s: &str) -> bool {
    text_nodes(s).iter().any(|n| says_english(n))
}

fn html_attr(s: &str) -> bool {
    attr_values(s, &["aria-label", "title", "alt", "placeholder", "aria-description", "aria-valuetext"])
        .iter()
        .any(|v| says_english(v))
}

fn rules() -> Vec<Rule> {
    vec![
        Rule::new(
            "html-text",
            literals(html_text),
            &[
                r#"let h = format!("<a href=\"/x\">Download now</a>");"#,
                r#"out.push_str("<p>Nothing here yet</p>");"#,
                r#"let h = "<li class=\"a\">Read the guide</li>";"#,
            ],
            &[
                r#"let h = format!("<a href=\"/x\">{}</a>", l10n::en("shell-download"));"#,
                r#"let h = format!("<p>{a} {b}</p>");"#,
                r#"let h = "<br><hr>";"#,
                r#"let s = "ul > li";"#,
                r#"let s = "<b>1.0</b> <code>azul-doc</code>";"#,
                r#"let f = |x| -> u32 { x };"#,
            ],
        ),
        Rule::new(
            "html-attr",
            literals(html_attr),
            &[
                r#"let h = "<button aria-label=\"Close\">";"#,
                r#"let h = format!("<img src=\"{u}\" alt=\"A picture of the editor\">");"#,
                r#"let h = "<input placeholder='Search the docs'>";"#,
                r#"let h = "<a title=\"Open the page\">";"#,
            ],
            &[
                r#"let h = format!("<button aria-label=\"{}\">", l10n::en("shell-close"));"#,
                r#"let h = format!("<a title=\"{t}\">");"#,
                r#"let h = "<div data-title=\"Some words\">";"#,
                r#"let h = "<img alt=\"\">";"#,
                r#"let h = "<a title=\"azul-doc\">";"#,
            ],
        ),
        Rule::new(
            "sentence",
            literals(is_sentence),
            &[
                r#"let s = "Not yet available.";"#,
                r#"let s = "Did you mean the other page?";"#,
                r#"let s = "This is built from the sources.";"#,
            ],
            &[
                r#"let s = "doc/templates/x";"#,
                r#"let s = "Two words.";"#,
                r#"let s = anyhow!("The page cannot be written to the folder.");"#,
                r#"let s = x.expect("The folder must exist before the page is written.");"#,
                r#"println!("Writing the pages to the output folder now.");"#,
                r#"let s = "lowercase start of the three words.";"#,
                r#"let s = "<p>Three words in a tag.</p>";"#,
            ],
        ),
    ]
}

/// The generators of the site among the compiled files of the crate.
fn site_files() -> Vec<azul_srcgate::Code> {
    let read = files(&workspace(), ROOTS, Orphans::Ignore).unwrap_or_else(|e| panic!("{}", e.join("\n")));
    read.into_iter()
        .filter(|f| READ.iter().any(|r| if r.ends_with('/') { f.rel.starts_with(r) } else { f.rel == *r }))
        .collect()
}

/// The strings of a script of the site, with their lines: `'..'` and `".."`, outside comments and
/// template literals (a template literal is markup the script builds and is read as a whole).
fn script_strings(src: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0usize, 1usize);
    // `azT('key', 'English')`: the English after a key is the fallback of that key, a text that is already extracted
    let mut fallback_next = false;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\n' => {
                line += 1;
                i += 1;
            }
            '/' if chars.get(i + 1) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 2;
            }
            '\'' | '"' | '`' => {
                let quote = c;
                let start_line = line;
                let lead: String = chars[..i].iter().rev().skip_while(|c| c.is_whitespace()).take(4).collect();
                let after_key_call = lead == "(Tza";
                let is_fallback = fallback_next && lead.starts_with(',');
                fallback_next = after_key_call;
                let mut s = String::new();
                i += 1;
                while i < chars.len() && chars[i] != quote {
                    if chars[i] == '\\' && i + 1 < chars.len() {
                        s.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    if chars[i] == '\n' {
                        line += 1;
                        if quote != '`' {
                            break;
                        }
                    }
                    s.push(chars[i]);
                    i += 1;
                }
                i += 1;
                if !is_fallback {
                    out.push((start_line, s));
                }
            }
            _ => i += 1,
        }
    }
    out
}

/// Whether a string of a script is English the reader sees: a capitalised word or words (`Copy`, `Search...`,
/// `Copied!`), or markup with a text node or an attribute of English words.
fn script_says_english(s: &str) -> bool {
    let t = s.trim();
    if t.contains('<') {
        return html_text(t) || html_attr(t);
    }
    let first = t.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    let word_chars = t.chars().all(|c| c.is_ascii_alphabetic() || " .,!?…'-".contains(c));
    // `Content-Type` is the name of a header, not a word that a reader sees
    let header = t.split('-').skip(1).any(|p| p.chars().next().is_some_and(|c| c.is_ascii_uppercase()));
    first && word_chars && !header && t.chars().any(|c| c.is_ascii_lowercase()) && says_english(t)
}

/// The scripts of the site, `doc/templates/*.js`, with the lines of their English strings. `i18n.js` has no words.
fn script_hits() -> Vec<Hit> {
    let dir = workspace().join("doc/templates");
    let mut names: Vec<_> =
        std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "js")).collect();
    names.sort();
    assert!(names.len() >= 5, "{} scripts in doc/templates: did the folder move?", names.len());
    let mut out = Vec::new();
    for p in names {
        // a library of someone else, not a text of the site
        if p.file_name().is_some_and(|n| n == "prism_code_highlighter.js") {
            continue;
        }
        let rel = format!("doc/templates/{}", p.file_name().unwrap().to_string_lossy());
        let src = std::fs::read_to_string(&p).unwrap();
        for (line, s) in script_strings(&src) {
            if script_says_english(&s) {
                out.push(Hit { rel: rel.clone(), line, rule: "script text".to_string(), text: s });
            }
        }
    }
    out
}

#[test]
fn the_rules_find_what_they_say_and_no_more() {
    self_test(&rules());
}

#[test]
fn the_script_rule_reads_strings_and_not_comments() {
    let src = "var a = 'Copy'; // 'Not this'\n/* 'nor this' */ var b = \"Search...\";\nvar c = '.az-class';\nvar d = 'Copied!';\n";
    let strings = script_strings(src);
    let said: Vec<&str> = strings.iter().filter(|(_, s)| script_says_english(s)).map(|(_, s)| s.as_str()).collect();
    assert_eq!(said, vec!["Copy", "Search...", "Copied!"], "{strings:?}");
    assert!(script_says_english("<button aria-label=\"Close\">"));
    assert!(!script_says_english("<button aria-label=\"azul-close\">"));
    assert!(!script_says_english("https://azul.rs"));
    assert!(!script_says_english("data-i18n"));
    assert!(!script_says_english("Content-Type"));
    // the English after a key is the fallback of that key
    let keyed = "b.textContent = azT('shell-copy', 'Copy'); b.title = 'Close';";
    let said: Vec<String> = script_strings(keyed).into_iter().map(|(_, s)| s).filter(|s| script_says_english(s)).collect();
    assert_eq!(said, vec!["Close".to_string()]);
}

#[test]
fn the_words_are_judged_as_a_reader_sees_them() {
    for said in ["Download now", "Read the guide", "Search the docs", "Close"] {
        assert!(says_english(said), "{said}");
    }
    for not in ["", "azul-doc", "shell-skip", "/path/to/x", "div", "{a}{b}", "https://azul.rs", "12px", "a::b"] {
        assert!(!says_english(not), "{not}");
    }
    assert_eq!(text_nodes("<a href=\"/x\">Download</a> and <b>more</b>"), vec!["Download", " and ", "more"]);
    assert!(text_nodes("ul > li").is_empty());
    assert_eq!(attr_values("<a title=\"T\" data-title=\"X\" alt='Y'>", &["title", "alt"]), vec!["T", "Y"]);
}

/// The generators of the site say no English words outside the budget.
#[test]
fn the_generators_of_the_site_say_no_english_words_outside_the_budget() {
    let read = site_files();
    assert!(read.len() >= 40, "{} generator files read: did the folder move?", read.len());
    let mut found = hits(&read, &rules());
    found.extend(script_hits());
    let wrong = Budget(BUDGET).judge(&found);
    assert!(
        wrong.is_empty(),
        "no English words in the generators of the site: {} finding(s) in {} files:\n{}",
        wrong.len(),
        read.len(),
        wrong.join("\n")
    );
}

/// A gate that read nothing would pass: the generators are in the module tree and are read.
#[test]
fn the_gate_reads_the_generators() {
    let read = site_files();
    let rels: Vec<&str> = read.iter().map(|f| f.rel.as_str()).collect();
    for shipped in ["doc/src/docgen/mod.rs", "doc/src/docgen/site_nav.rs", "doc/src/marketing.rs", "doc/src/dllgen/deploy.rs"] {
        assert!(rels.contains(&shipped), "{shipped} is not read: {} files", rels.len());
    }
    assert!(!rels.iter().any(|r| r.ends_with("_test.rs") || r.ends_with("_tests.rs")), "a test file is read");
    assert!(!rels.iter().any(|r| r.starts_with("doc/src/l10n/")), "the l10n module is not a generator");
}
