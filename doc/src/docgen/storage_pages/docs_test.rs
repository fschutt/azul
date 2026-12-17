use super::*;
use crate::docgen::product_docs;
use crate::docgen::site_map::SiteMap;
use crate::docgen::heading_scale_test::{rule_of, FLORA, PRODUCT};

fn content() -> Content {
    Content::parse(server::CONTENT).unwrap()
}

fn storage_page() -> String {
    let map = SiteMap::embedded();
    storage_docs_page(map.product(SERVER_PRODUCT).unwrap(), &content()).unwrap()
}

fn sdk_page() -> String {
    let map = SiteMap::embedded();
    sdk_docs_page(map.product(SDK_PRODUCT).unwrap()).unwrap()
}

/// The part of a page after the heading of its docs column: what the contents list points into.
fn content_part(html: &str) -> &str {
    &html[html.find("<div class=\"docs-content pd-content\">").unwrap()..]
}

/// The words of a text in lower case, the apostrophe kept (`you're`).
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The words of a text that address the reader: `you`, `your` and the forms of them.
fn you_words(text: &str) -> Vec<String> {
    words(text)
        .into_iter()
        .filter(|w| matches!(w.as_str(), "you" | "your" | "yours" | "yourself" | "you're" | "you'll" | "you've"))
        .collect()
}

fn you_in(text: &str) -> bool {
    !you_words(text).is_empty()
}

/// What a reader sees of some html: the text between the tags.
fn plain(html: &str) -> String {
    html.split('<').filter_map(|part| part.split_once('>').map(|(_, t)| t)).collect::<Vec<_>>().join(" ")
}

/// The contents list and every heading of a page, as html.
fn headings_of(html: &str) -> Vec<String> {
    let toc_start = html.find("<nav class=\"pd-toc\"").unwrap();
    let mut out = vec![html[toc_start..toc_start + html[toc_start..].find("</nav>").unwrap()].to_string()];
    for open in ["<h1>", "<h2 id="] {
        let mut rest = html;
        while let Some(i) = rest.find(open) {
            let end = rest[i..].find("</h").unwrap();
            out.push(rest[i..i + end].to_string());
            rest = &rest[i + end..];
        }
    }
    out
}

/// The part of a page between the heading of one section and the heading of the next one.
fn section_html<'a>(html: &'a str, id: &str, next: &str) -> &'a str {
    let from = html.find(&format!("<h2 id=\"{id}\">")).unwrap_or_else(|| panic!("no section {id}"));
    let to = html.find(&format!("<h2 id=\"{next}\">")).unwrap_or_else(|| panic!("no section {next}"));
    &html[from..to]
}

/// The text of each `<li>` of the first list in some html.
fn items_of(html: &str) -> Vec<&str> {
    let list = &html[html.find("<ul>").expect("a list")..];
    let list = &list[..list.find("</ul>").expect("the end of the list")];
    list.split("<li>").skip(1).map(|item| item.split("</li>").next().unwrap()).collect()
}

#[test]
fn every_insert_of_the_storage_docs_is_made_and_nothing_is_left_over() {
    let html = storage_page();
    assert!(!html.contains("<!-- insert:"), "every insert is replaced");
    for name in product_docs::markers(STORAGE_MD) {
        assert!(
            name == "downloads" || name.starts_with("figure:"),
            "`{name}` is an insert that the docs know"
        );
    }
    assert!(storage_insert(&content(), "nothing").is_err());
    assert!(storage_insert(&content(), "figure:nothing").unwrap_err().contains("no picture"));
}

#[test]
fn every_picture_of_the_content_file_is_somewhere_on_the_two_pages() {
    let content = content();
    let docs_ids: Vec<String> = product_docs::markers(STORAGE_MD)
        .into_iter()
        .filter_map(|n| n.strip_prefix("figure:").map(str::to_string))
        .collect();
    for p in &content.pictures {
        let in_showcase = content.showcase.blocks.iter().any(|b| b.picture == p.id);
        let in_docs = docs_ids.contains(&p.id);
        assert!(in_showcase || in_docs, "the picture `{}` is shown nowhere", p.id);
    }
    for id in &docs_ids {
        assert!(content.picture(id).is_some(), "the docs show `{id}`, which is not listed");
    }
}

#[test]
fn a_figure_has_its_size_and_its_alt_text() {
    let content = content();
    let p = &content.pictures[0];
    let html = figure_html(&content, &p.id).unwrap();
    assert!(html.starts_with("<figure class=\"pd-figure\"><img src=\"/storage-pages/img/"));
    assert!(html.contains(&format!("width=\"{}\" height=\"{}\"", p.width, p.height)));
    assert!(html.contains(&format!("alt=\"{}\"", esc(&p.alt))));
    assert!(html.contains("loading=\"lazy\""));
}

#[test]
fn the_downloads_section_links_every_file_of_the_release_once() {
    let content = content();
    let s = content.downloads.as_ref().unwrap();
    let html = storage_page();
    let start = format!("href=\"https://github.com/{}/", s.repo);
    let mut got: Vec<String> = Vec::new();
    let mut rest = html.as_str();
    while let Some(i) = rest.find(&start) {
        let from = i + "href=\"".len();
        let len = rest[from..].find('"').unwrap();
        got.push(rest[from..from + len].to_string());
        rest = &rest[from + len..];
    }
    let want: Vec<String> = downloads::files(s, &content.download, &content.extra_files)
        .iter()
        .map(|f| downloads::url(s, f))
        .collect();
    assert_eq!(got, want, "the table lists every file in order and nothing else is linked");
    assert!(html.contains("<div class=\"docs-card-grid\">"), "the files are tiles");
    assert!(html.contains("sha256sum --check --ignore-missing SHA256SUMS"), "how to check a download");
}

#[test]
fn the_contents_list_of_each_page_matches_its_headings() {
    for html in [storage_page(), sdk_page()] {
        let toc_start = html.find("<nav class=\"pd-toc\"").unwrap();
        let toc = &html[toc_start..toc_start + html[toc_start..].find("</nav>").unwrap()];
        let links: Vec<&str> = toc
            .split("<a href=\"#")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        assert!(links.len() >= 8, "{links:?}");
        let body = content_part(&html);
        for id in &links {
            assert!(body.contains(&format!("<h2 id=\"{id}\">")), "{id}");
        }
        assert_eq!(body.matches("<h2 ").count(), links.len());
        // one level of headings for the text. The tile of a download has the heading of the tiles of the apps, `h4`: it is
        // the name of the file inside its tile, no heading of the text, so the list of contents does not list it
        let mut text = body.to_string();
        for tile in tiles_of(body) {
            text = text.replace(tile, "");
        }
        assert!(!text.contains("<h3") && !text.contains("<h4"));
    }
}

#[test]
fn the_sdk_docs_list_every_use_case_and_the_whole_api() {
    let html = sdk_page();
    let snippets = sync_sdk::embedded().unwrap();
    for case in &snippets.cases {
        // the title in bold, and the sentence after it for the use case that has one
        let text = if case.text.is_empty() { String::new() } else { format!(" {}", esc(&case.text)) };
        let item = format!("<li><strong>{}.</strong>{text}</li>\n", esc(&case.title));
        assert!(html.contains(&item), "{}: {item}", case.id);
    }
    let api = parse::parse_api(sync_sdk::API_TEXT).unwrap();
    for class in &api.classes {
        // a class with fields is one block that names it; a class with calls only is named above its block
        let named = if class.fields.is_empty() {
            format!("<strong>{}</strong>", class.name)
        } else {
            format!("<pre><code>class {} {{", class.name)
        };
        assert!(html.contains(&named), "{}", class.name);
        for m in &class.methods {
            assert!(html.contains(&format!("{}(", m.name)), "{}.{}", class.name, m.name);
        }
    }
    for e in &api.enums {
        assert!(html.contains(&format!("<pre><code>enum {} {{", e.name)), "{}", e.name);
    }
    assert!(html.contains("SyncClient.connect(service: string, login: string) -&gt; SyncClient or SyncError"));
    assert!(html.contains(".list(prefix: string) -&gt; list StorageObjectInfo or SyncError"));
}

/// The text of every block of code of a page: the lines, as the reader sees them.
fn blocks_of(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<pre><code>") {
        let from = i + "<pre><code>".len();
        let len = rest[from..].find("</code></pre>").expect("a block ends");
        out.push(
            rest[from..from + len]
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&amp;", "&"),
        );
        rest = &rest[from + len..];
    }
    out
}

/// The API as `api.txt` says it, read here line by line and not through the parser of the generator: the
/// enums with their variants, then each class with the lines of its fields and of its calls, as a block shows them.
type Source = (Vec<(String, Vec<String>)>, Vec<(String, Vec<String>, Vec<String>)>);

fn source_of_api() -> Source {
    let mut enums = Vec::new();
    let mut classes: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    for line in sync_sdk::API_TEXT.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (Some(&first), true) = (words.first(), !line.trim_start().starts_with('#')) else {
            continue;
        };
        match first {
            "enum" => enums.push((
                words[1].to_string(),
                words[2..].iter().map(|v| (*v).to_string()).collect(),
            )),
            "class" => classes.push((words[1].to_string(), Vec::new(), Vec::new())),
            "field" => {
                let c = classes.last_mut().expect("a field has a class");
                c.1.push(format!("{}: {}", words[1], words[2..].join(" ")));
            }
            "static" | "method" => {
                let c = classes.last_mut().expect("a call has a class");
                let text = line.trim()[first.len()..].trim();
                let (head, ret) = text.split_once(" -> ").expect("a call has a result");
                let (ret, fails) = match ret.trim().strip_suffix('!') {
                    Some(r) => (r, true),
                    None => (ret.trim(), false),
                };
                let ret = if ret == "unit" { "nothing" } else { ret };
                let head = if first == "static" { format!("{}.{head}", c.0) } else { format!(".{head}") };
                c.2.push(format!("{head} -> {ret}{}", if fails { " or SyncError" } else { "" }));
            }
            _ => {}
        }
    }
    (enums, classes)
}

#[test]
fn every_type_block_lists_exactly_the_fields_of_its_source_one_to_a_line() {
    let blocks = blocks_of(&sdk_page());
    let (enums, classes) = source_of_api();
    assert!(enums.len() >= 6 && classes.len() >= 20, "{} enums, {} classes", enums.len(), classes.len());
    for (name, variants) in &enums {
        let block = blocks
            .iter()
            .find(|b| b.starts_with(&format!("enum {name} {{\n")))
            .unwrap_or_else(|| panic!("no block for the enum {name}"));
        let lines: Vec<&str> = block.lines().collect();
        let want: Vec<String> = variants.iter().map(|v| format!("    {v}")).collect();
        assert_eq!(&lines[1..lines.len() - 1], want.iter().map(String::as_str).collect::<Vec<_>>(), "{name}");
        assert_eq!(lines.last(), Some(&"}"));
    }
    let mut with_fields = 0;
    for (name, fields, calls) in &classes {
        let block = blocks.iter().find(|b| b.starts_with(&format!("class {name} {{\n")));
        if fields.is_empty() {
            assert!(block.is_none(), "{name} has no fields and no block of fields");
        } else {
            with_fields += 1;
            let lines: Vec<&str> = block.unwrap_or_else(|| panic!("no block for the class {name}")).lines().collect();
            let want: Vec<String> = fields.iter().map(|f| format!("    {f}")).collect();
            assert_eq!(&lines[1..lines.len() - 1], want.iter().map(String::as_str).collect::<Vec<_>>(), "{name}");
            assert_eq!(lines.last(), Some(&"}"));
        }
        if !calls.is_empty() {
            let block = blocks.iter().find(|b| b.lines().next() == Some(calls[0].as_str()));
            let lines: Vec<&str> = block.unwrap_or_else(|| panic!("no block of calls for {name}")).lines().collect();
            assert_eq!(lines, calls.iter().map(String::as_str).collect::<Vec<_>>(), "the calls of {name}");
        }
    }
    assert!(with_fields >= 15, "{with_fields} types with fields");
    // nothing else is a block: the enums, the types with fields and the types with calls
    let calls = classes.iter().filter(|c| !c.2.is_empty()).count();
    assert_eq!(blocks.len(), enums.len() + with_fields + calls);
}

#[test]
fn the_sdk_docs_say_payment_and_use_no_you_or_your() {
    let html = sdk_page();
    assert!(html.contains("<h2 id=\"payment\">Payment</h2>"));
    assert!(!html.contains("How you pay") && !html.contains("how-you-pay"));
    // every heading, the contents list and the title
    for h in headings_of(&html) {
        assert!(!you_in(&h), "a heading says you: {h}");
    }
    // every sentence of the content, code blocks included
    let body = content_part(&html);
    let body = &body[..body.find("</main>").unwrap_or(body.len())];
    let found = you_words(&plain(body));
    assert!(found.is_empty(), "the docs say {found:?}");
    // the use cases printed on the page come from use_cases.txt: their titles and texts say no you either
    let snippets = sync_sdk::embedded().unwrap();
    for case in &snippets.cases {
        assert!(!you_in(&format!("{} {}", case.title, case.text)), "{}", case.id);
    }
}

#[test]
fn every_command_of_the_docs_is_a_subcommand_of_azctl() {
    let known = [
        "status", "check", "disks", "capacity", "connections", "selftest", "locate", "map", "server", "repair",
        "rollout", "image", "prices", "alerts", "dev",
    ];
    let mut seen = 0;
    for line in STORAGE_MD.lines() {
        let Some(rest) = line.trim().strip_prefix("azctl ") else {
            continue;
        };
        if rest.starts_with('<') {
            continue;
        }
        let word = rest.split_whitespace().next().unwrap();
        assert!(known.contains(&word), "`{line}`: `{word}` is not a command that the docs know");
        seen += 1;
    }
    assert!(seen >= 10, "the docs show commands to copy: {seen}");
}

/// The files of the release, as the table of the docs page listed them: the names, in order, the checksums last.
const FILES: [&str; 9] = [
    "AzCtl-linux-x86_64.tar.gz",
    "AzCtl-macos-arm64.tar.gz",
    "AzCtl-macos-x86_64.tar.gz",
    "AzCtl-windows-x86_64.zip",
    "AzCtl-android-arm64.apk",
    "StorageServer-x86_64.iso",
    "StorageServer-x86_64.kernel.config",
    "SOURCES.txt",
    "SHA256SUMS",
];

/// The tiles of a page: each `<a class="docs-card"...>` up to its `</a>`.
fn tiles_of(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find("<a class=\"docs-card\"") {
        let end = rest[i..].find("</a>").expect("the end of a tile") + "</a>".len();
        out.push(&rest[i..i + end]);
        rest = &rest[i + end..];
    }
    out
}

/// What is between `<open` and `</tag>` of the first element that starts with `open`.
fn text_of<'a>(html: &'a str, open: &str, tag: &str) -> Option<&'a str> {
    let at = html.find(open)? + open.len();
    let text = &html[at..];
    Some(&text[..text.find(&format!("</{tag}>"))?])
}

