use super::*;
use crate::docgen::product_docs;
use crate::docgen::site_map::SiteMap;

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
fn the_storage_docs_have_the_sections_of_the_owner_in_order_and_the_drive_command_line_after_the_keys() {
    let parsed = product_docs::parse(STORAGE_MD).unwrap();
    let ids: Vec<&str> = parsed.sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "overview",
            "downloads",
            "install-and-set-up",
            "azctl",
            "commands",
            "data-protection",
            "security-and-keys",
            "backups-from-the-command-line",
            "interface-and-buckets",
            "selling-storage"
        ]
    );
    assert_eq!(parsed.title, "Storage Server");
}

#[test]
fn the_sdk_docs_have_the_sections_of_the_owner_in_order() {
    let parsed = product_docs::parse(SDK_MD).unwrap();
    let ids: Vec<&str> = parsed.sections.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "overview",
            "use-cases",
            "login-and-storage",
            "encryption-and-keys",
            "spaces-and-teams",
            "sync-and-versions",
            "sharing",
            "api",
            "payment"
        ]
    );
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
fn the_docs_pages_say_no_status() {
    for html in [storage_page(), sdk_page()] {
        assert!(!html.contains("Status:"));
        assert!(!html.contains("pf-status") && !html.contains("pf-flag"));
        assert!(html.contains("Product still in Beta"), "the beta bar says it");
    }
}

#[test]
fn the_docs_pages_are_in_the_navigation_of_their_product() {
    let storage = storage_page();
    assert!(storage.contains("href=\"/storage/docs\""));
    assert!(storage.contains("data-accent=\"pink\""));
    let sdk = sdk_page();
    assert!(sdk.contains("href=\"/sdk/docs\""));
    assert!(sdk.contains("data-accent=\"red\""));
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
        assert!(html.contains(&esc(&case.title)), "{}", case.title);
        assert!(html.contains(&esc(&case.text)), "{}", case.id);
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

#[test]
fn the_sdk_api_is_code_blocks_with_the_whole_surface_its_types_and_what_a_type_means() {
    let html = sdk_page();
    // a time is a whole number, an optional value ends in `?`, a list of strings is `strings`
    assert!(html.contains(".restore_as_of(path: string, time: i64) -&gt; StorageObjectInfo or SyncError"));
    assert!(html.contains(".list_page(prefix: string, continuation: string?, max_keys: u32) -&gt; StorageListPage or SyncError"));
    assert!(html.contains(".pin(paths: strings, on: bool) -&gt; nothing or SyncError"));
    assert!(html.contains("    modified: i64?\n"));
    assert!(html.contains("    objects: list StorageObjectInfo\n"));
    // the three calls of the cancel type, one line each
    assert!(html.contains(
        "<pre><code>StorageCancel.create() -&gt; StorageCancel\n.cancel() -&gt; nothing\n.is_cancelled() -&gt; bool</code></pre>"
    ));
    // a call that returns a value that is no class
    assert!(html.contains(".invite() -&gt; string or SyncError"));
    assert!(html.contains(".is_cancelled() -&gt; bool\n") || html.contains(".is_cancelled() -&gt; bool<"));
    // the error says what went wrong in two ways, and a call can be unsupported
    assert!(html.contains("    kind: SyncErrorKind\n"));
    assert!(html.contains("<pre><code>enum SyncErrorKind {"));
    assert!(html.contains("unsupported calls return kind <code>Unsupported</code>"), "a call that a drive does not offer says so");
    for sentence in [
        "A type ending in",
        "is a list of strings",
        "is a byte buffer",
        "whole Unix seconds since 1970-01-01",
        "A result followed by <code>or SyncError</code> can fail.",
        "<code>nothing</code> means the call has no result.",
    ] {
        assert!(html.contains(sentence), "`{sentence}` is not in the API section");
    }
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
fn the_sdk_docs_have_no_table_and_no_sentence_full_of_inline_code_for_a_type() {
    let html = sdk_page();
    assert!(!html.contains("<table") && !html.contains("<tr>") && !html.contains("<th>"), "no table on /sdk/docs");
    assert!(!html.contains("has the fields") && !html.contains("</strong> is one of"));
    // the code of a type is a block, never a run of inline spans in a sentence
    let api = content_part(&html);
    let api = &api[api.find("<h2 id=\"api\">").unwrap()..api.find("<h2 id=\"payment\">").unwrap()];
    for p in api.split("<p>").skip(1) {
        let p = &p[..p.find("</p>").unwrap()];
        assert!(p.matches("<code>").count() <= 6, "a sentence with many inline code spans: {p}");
    }
    // the blocks are fenced-block markup, so the Copy button and the scrolling of the docs shell apply to them
    assert!(api.matches("<pre><code>").count() >= 25);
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
fn a_block_of_code_on_a_docs_page_scrolls_sideways_on_a_phone_and_never_widens_the_page() {
    let css = include_str!("../../../templates/docs-product.css");
    // the column may shrink below its content, and a block holds to it
    let column = &css[css.find(".pd-content { max-width").unwrap()..];
    let column = &column[..column.find("}").unwrap()];
    assert!(column.contains("min-width: 0"), "{column}");
    let block = &css[css.find(".pd-content pre,\n.pd-content .docs-pre {").unwrap()..];
    let block = &block[..block.find("}").unwrap()];
    assert!(block.contains("max-width: 100%"), "{block}");
    assert!(css.contains(".pd-content pre { overflow-x: auto; }"));
    assert!(css.contains(".pd-content pre code { white-space: pre; overflow-wrap: normal; }"));
    // the phone rule: in the block of the narrow window, with the room of the Copy button
    let phone = &css[css.find("@media (max-width: 900px)").unwrap()..];
    let phone = &phone[..phone.find("\n}\n").unwrap()];
    let rule = &phone[phone.find(".pd-content pre,\n    .pd-content pre[class*=\"language-\"] {").expect("a rule for the blocks on a phone")..];
    let rule = &rule[..rule.find('}').unwrap()];
    assert!(rule.contains("overflow-x: auto"), "{rule}");
    assert!(rule.contains("padding: 14px 76px 14px 14px"), "the Copy button keeps its room: {rule}");
    // the page layout is one column of minmax(0, 1fr) on a phone, so a long line cannot widen the grid
    assert!(phone.contains("grid-template-columns: minmax(0, 1fr)"), "{phone}");
}

#[test]
fn the_sdk_docs_carry_the_text_that_left_the_sdk_page() {
    let html = sdk_page();
    for held in [
        "Nightly database backups.",
        "One call replaces a leaked login: it rotates space keys, revokes the old device, and issues a new device key.",
        "a paper recovery code",
        "Roles: manager, editor, viewer, and uploader.",
        "Two-way sync never overwrites conflicts: one copy keeps its name, the other gets the device name and date, and edits beat deletes.",
        "Credits are prepaid and never billed after use, using the same fixed storage tiers as AzDrive.",
    ] {
        assert!(html.contains(held), "`{held}` is not on the docs page");
    }
}

#[test]
fn the_pages_are_written_to_their_own_addresses() {
    let map = SiteMap::embedded();
    let pages = pages(&map, &content()).unwrap();
    let paths: Vec<&str> = pages.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(paths, ["storage/docs", "sdk/docs"]);
    let storage = map.product(SERVER_PRODUCT).unwrap();
    assert_eq!(href_of(storage, STORAGE_DOCS_PAGE).unwrap(), "/storage/docs");
    assert!(href_of(storage, "nothing").unwrap_err().contains("no page"));
}

#[test]
fn a_docs_page_has_no_line_above_its_title_no_subtitle_and_no_word_above_the_contents() {
    for html in [storage_page(), sdk_page()] {
        assert!(!html.contains("docs-eyebrow") && !html.contains("docs-lede") && !html.contains("pd-toc-title"));
        let h1 = html.find("<h1>").unwrap();
        let hero = &html[html[..h1].rfind("<section").unwrap()..html[h1..].find("</section>").unwrap() + h1];
        assert_eq!(hero.matches("<p").count(), 0, "the hero holds the title only: {hero}");
    }
    assert!(storage_page().contains("<h1>Storage Server</h1>"));
    assert!(sdk_page().contains("<h1>Sync SDK</h1>"));
}

#[test]
fn the_docs_are_called_documentation_in_the_map_and_in_the_navigation() {
    let map = SiteMap::embedded();
    for (product, id) in [(SERVER_PRODUCT, STORAGE_DOCS_PAGE), (SDK_PRODUCT, SDK_DOCS_PAGE)] {
        let page = map.product(product).unwrap().pages().find(|p| p.id == id).unwrap();
        assert_eq!(page.title, "Documentation");
    }
    assert!(storage_page().contains(">Documentation</a>"), "the nav popover link");
    assert!(sdk_page().contains(">Documentation</a>"));
}

#[test]
fn the_storage_docs_hold_the_long_material_in_the_words_without_cli_and_without_tape() {
    let html = storage_page();
    let content = content_part(&html);
    for held in [
        "Install and set up",
        "any 2 dead disks",
        "Amazon's servers",
        "Selling storage",
        "azctl check",
        "tar -xzf AzCtl-linux-x86_64.tar.gz",
    ] {
        assert!(content.contains(held), "`{held}` is not on the docs page");
    }
    assert!(!content.contains("--cli"), "AzCtl is one program: a command is written as a subcommand");
    // a page says what exists: nothing about parts that are not built
    assert!(!content.contains("Cheaper storage for cold data") && !content.contains("not built yet"), "no Planned section");
    // what a customer does not need is not on the page: preset names, prices, hardware and security numbers,
    // rebuild times, protocol names of the planning
    for cut in ["stage0", "EUR ", "192 TB", "Gbit", "azlin/1", "5 to 31 hours", "preliminary"] {
        assert!(!content.contains(cut), "`{cut}` is internal and is not on the docs page");
    }
}

#[test]
fn the_drive_command_line_section_says_the_rule_and_claims_only_what_exists_today() {
    let html = storage_page();
    let content = content_part(&html);
    for held in [
        "A backup host holds only a public key",
        "so it can write backups without reading them",
        "Restoring requires the private key",
        "backups cannot be decrypted or recovered",
        "PostgreSQL 14, MySQL 8.0, MariaDB 11, MongoDB 7, Redis 6, and SQLite",
        "mongorestore --archive",
        "Static Linux binaries (<code>x86_64</code> and <code>aarch64</code>)",
        "there is no Windows build.",
        "rather than live Azlin storage",
        "checking every chunk's SHA-256 and size",
    ] {
        assert!(content.contains(held), "`{held}` is not on the docs page");
    }
    // what is not there yet is said once, in the sentence that says it is not there
    let section = STORAGE_MD
        .split("## Backups from the command line")
        .nth(1)
        .and_then(|s| s.split("\n## ").next())
        .expect("the section");
    let (works, not_yet) = section.split_once("**What is not there yet.**").expect("a paragraph of what is missing");
    for missing in ["--pairing", "--device-code", "--restore-test", "backup dir", "Windows Task Scheduler"] {
        assert!(!works.contains(missing), "`{missing}` is named before the paragraph that says it is missing");
    }
    assert!(not_yet.contains("--pairing") && not_yet.contains("--restore-test") && not_yet.contains("Windows Task Scheduler"));
    // every command of the code blocks is a subcommand of azdrive that exists
    let known = ["put", "get", "ls", "rm", "backup", "restore", "hook", "login", "logout", "whoami", "keygen", "completions", "man", "help"];
    let mut seen = 0;
    for line in section.lines() {
        let line = line.trim();
        let command = line.strip_prefix("sudo ").unwrap_or(line);
        let Some(rest) = command.strip_prefix("azdrive ") else {
            continue;
        };
        let word = rest.split_whitespace().next().unwrap();
        assert!(known.contains(&word), "`{line}`: `{word}` is not a command of azdrive");
        for gone in ["--pairing", "--device-code", "--restore-test", "backup dir", "--password "] {
            assert!(!line.contains(gone), "`{line}` uses `{gone}`");
        }
        seen += 1;
    }
    assert!(seen >= 8, "the code blocks show the commands: {seen}");
}

#[test]
fn no_page_of_the_storage_product_says_tape() {
    // The medium is no business of the customer. Not the pages, not the sample output of AzCtl, not the
    // texts they are made from. The one place that names it is the note under the big sizes in the price box of
    // the sdk page (`mod_test.rs`), where it says why they are on request only.
    let map = SiteMap::embedded();
    let server = crate::docgen::storage_pages::server_page(map.product(SERVER_PRODUCT).unwrap(), &content(), "/storage/docs");
    let texts = [
        ("the storage page", server),
        ("the storage docs page", storage_page()),
        ("the sdk docs page", sdk_page()),
        ("the storage docs text", STORAGE_MD.to_string()),
        ("the sdk docs text", SDK_MD.to_string()),
        ("the content file of the storage page", server::CONTENT.to_string()),
    ];
    for (what, text) in texts {
        let found = text.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| w == "tape" || w == "tapes");
        assert!(!found, "{what} says tape");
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

#[test]
fn the_docs_say_azctl_is_the_window_and_the_command_line_and_show_a_sample() {
    let html = storage_page();
    assert!(html.contains("AzCtl combines the desktop app and CLI in one standalone executable."));
    assert!(html.contains("AzCtl runs the same commands in the terminal with the same output as the desktop app."));
    assert!(html.contains("Sample output with made-up data:"));
    assert!(html.contains("3 disks, worst first") && html.contains("NODE  DISK  WAITING"));
}

#[test]
fn the_releases_page_of_the_storage_server_leads_back_at_the_top_and_ends_with_no_link() {
    let map = SiteMap::embedded();
    let product = map.product(SERVER_PRODUCT).unwrap();
    let html = storage_releases_page(product, &content(), "/storage/docs");
    let back = format!("<p class=\"app-links\"><a href=\"/storage\">&larr; {}</a></p>", product.name);
    assert!(html.contains(&back), "{html}");
    assert!(html.find(&back).unwrap() < html.find("<h2>Downloads</h2>").unwrap(), "the way back stands before the downloads");
    assert!(!html.contains("<p><a href=\"/storage\">"), "no paragraph of its own holds the name: {html}");
    // nothing after the sentence about the checksums but the end of the page
    let tail = &html[html.find("before using it.</p>").expect("the sentence about the checksums")..];
    assert!(!tail[..tail.find("</main>").unwrap()].contains("<a "), "{tail}");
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

#[test]
fn the_files_are_the_tiles_of_the_apps_in_the_order_of_the_old_table_and_no_page_has_a_table() {
    let html = storage_page();
    let section = section_html(&html, "downloads", "install-and-set-up");
    // one grid of the tiles of the apps, one tile for each file: the same names in the same order, the checksums last
    assert_eq!(section.matches("<div class=\"docs-card-grid\">").count(), 1);
    let tiles = tiles_of(section);
    let files: Vec<&str> = tiles.iter().copied().map(|t| text_of(t, "<p class=\"docs-card-file\">", "p").unwrap()).collect();
    assert_eq!(files, FILES);
    assert_eq!(content_part(&html).matches("docs-card-file").count(), FILES.len(), "no tile outside the section");
    // the file is the link of its tile, to the release
    let release = content();
    let settings = release.downloads.as_ref().unwrap();
    for (tile, file) in tiles.iter().zip(FILES) {
        assert!(tile.starts_with(&format!("<a class=\"docs-card\" href=\"{}\">", downloads::url(settings, file))), "{tile}");
    }
    // these are no builds for a system: no `data-os` and no script that moves the tiles
    assert!(!section.contains("data-os") && !section.contains("<script"), "{section}");
    // the heading says what the file is, the second line (where it has one) says something else
    for tile in &tiles {
        let heading = text_of(tile, "<h4>", "h4").unwrap();
        let file = text_of(tile, "<p class=\"docs-card-file\">", "p").unwrap();
        assert_ne!(heading, file, "{tile}");
        if let Some(about) = text_of(tile, "<p class=\"docs-card-about\">", "p") {
            assert_eq!(downloads::repeated_word(heading, about), None, "the second line repeats the heading: {tile}");
            assert_ne!(about, heading, "{tile}");
        }
    }
    // no table on the docs page, and none on the page of the releases, which has the same tiles
    let releases = storage_releases_page(
        SiteMap::embedded().product(SERVER_PRODUCT).unwrap(),
        &content(),
        "/storage/docs",
    );
    for (what, page) in [("/storage/docs", &html), ("/storage/releases", &releases)] {
        for tag in ["<table", "<thead", "<tbody", "<tr>", "<td>", "<th>"] {
            assert!(!page.contains(tag), "`{tag}` on {what}");
        }
    }
    let on_releases: Vec<&str> =
        tiles_of(&releases).into_iter().map(|t| text_of(t, "<p class=\"docs-card-file\">", "p").unwrap()).collect();
    assert_eq!(on_releases, FILES, "the page of the releases lists the same files");
    // the file has no table, and the build refuses one
    for line in STORAGE_MD.lines() {
        assert!(!line.trim_start().starts_with('|'), "a table line in storage_docs.md: {line}");
    }
    assert!(product_docs::parse(&STORAGE_MD.replace("## Commands\n", "## Commands\n\n| a | b |\n|---|---|\n")).is_err());
}

#[test]
fn the_tiles_fit_a_phone_with_the_grid_of_the_apps_and_the_sheet_has_no_rule_for_a_table() {
    let docs_css = include_str!("../../../templates/docs-product.css");
    let flora = include_str!("../../../templates/flora.css");
    // the style sheet of the docs pages has nothing left for the table, the box and the rows of the old list
    for gone in ["sp-files", "table", "is-missing"] {
        assert!(!docs_css.contains(gone), "`{gone}` is still in docs-product.css");
    }
    // the tiles are the grid of the apps: one tile is at least 260 px wide and the grid is as many as fit, so on a phone
    // of 412 px (the page has 24 px at each side) it is one column of 364 px, and a tile cannot widen the page
    let rule = |from: &str| -> String {
        let at = flora.find(from).unwrap_or_else(|| panic!("no rule `{from}`"));
        flora[at..at + flora[at..].find('}').unwrap()].to_string()
    };
    let grid = rule(".docs-card-grid {");
    let min: u32 = grid
        .split("minmax(")
        .nth(1)
        .and_then(|rest| rest.split("px").next())
        .and_then(|n| n.trim().parse().ok())
        .unwrap_or_else(|| panic!("{grid}"));
    assert!(grid.contains("repeat(auto-fill, minmax("), "{grid}");
    let padding: u32 = rule(".container {")
        .split("padding: 0 ")
        .nth(1)
        .and_then(|rest| rest.split("px").next())
        .and_then(|n| n.trim().parse().ok())
        .expect("the padding of the page");
    assert!(min + 2 * padding <= 412, "a tile of {min} px does not fit a column of {} px", 412 - 2 * padding);
    // the file name breaks anywhere, so the longest name cannot push the tile wider than its column
    assert!(rule(".docs-card .docs-card-file {").contains("overflow-wrap: anywhere"));
    // the second line is the text of the page, as strong as the rules of the prose of a docs page, and left-aligned
    let about = rule(".docs-card .docs-card-about {");
    assert!(about.contains("text-align: left") && about.contains("margin: 6px 0 0"), "{about}");
    // the column of a docs page is one minmax(0, 1fr) on a phone
    let phone = &docs_css[docs_css.find("@media (max-width: 900px)").unwrap()..];
    assert!(phone[..phone.find("\n}\n").unwrap()].contains("grid-template-columns: minmax(0, 1fr)"));
}

#[test]
fn the_commands_the_layouts_and_the_comparison_are_lists_with_every_row_of_the_old_tables() {
    let html = storage_page();
    // the 15 rows of the commands, each one `command: what it does`, then the three global options
    let commands = section_html(&html, "commands", "data-protection");
    let (list, options) = commands.split_once("Global options on every command:").expect("the global options");
    let items = items_of(list);
    let first = [
        "status", "check", "disks", "capacity", "connections", "selftest", "locate object &lt;bucket&gt; &lt;key&gt;",
        "map show", "server add", "repair status", "rollout start &lt;version&gt;", "image list", "prices show",
        "alerts list", "dev up",
    ];
    assert_eq!(items.len(), first.len(), "{items:?}");
    for (item, command) in items.iter().zip(first) {
        assert!(item.starts_with(&format!("<code>{command}</code>")), "`{command}` is not first in `{item}`");
        assert!(item.contains("</code>: "), "a command and what it does: {item}");
    }
    assert_eq!(items_of(options).len(), 3, "--env, --dry-run, --json");
    // the four layouts, each with what it survives
    let layouts = items_of(section_html(&html, "data-protection", "security-and-keys"));
    assert_eq!(layouts.len(), 4, "{layouts:?}");
    assert_eq!(layouts[0], "One server with 12 disks: survives any 2 dead disks.");
    assert!(layouts.iter().all(|l| l.contains(": survives ")), "{layouts:?}");
    // S3 and the Storage Server, one pair of lines for each of the four rows
    let section = section_html(&html, "interface-and-buckets", "selling-storage");
    for topic in ["Interface", "Keys", "Servers", "Bill"] {
        let at = section.find(&format!("<strong>{topic}.</strong>")).unwrap_or_else(|| panic!("no `{topic}`"));
        let pair = items_of(&section[at..]);
        assert_eq!(pair.len(), 2, "{topic}: {pair:?}");
        assert!(pair[0].starts_with("S3: ") && pair[1].starts_with("Storage Server: "), "{topic}: {pair:?}");
    }
}

#[test]
fn the_storage_docs_say_no_you_or_your_in_a_heading_a_sentence_or_the_text_of_a_picture() {
    let html = storage_page();
    for h in headings_of(&html) {
        assert!(!you_in(&h), "a heading says you: {h}");
    }
    let body = content_part(&html);
    let body = &body[..body.find("</main>").unwrap_or(body.len())];
    let found = you_words(&plain(body));
    assert!(found.is_empty(), "the docs say {found:?}");
    // the text a picture has for the ones who do not see it
    for alt in body.split("alt=\"").skip(1) {
        let alt = alt.split('"').next().unwrap();
        assert!(!you_in(alt), "a picture says you: {alt}");
    }
    // and the file the page is made of
    assert!(you_words(STORAGE_MD).is_empty(), "storage_docs.md says {:?}", you_words(STORAGE_MD));
}
