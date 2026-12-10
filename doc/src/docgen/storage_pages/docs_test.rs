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
            "how-you-pay"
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
    assert!(html.contains("<table class=\"sp-files\">"));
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
        assert!(!body.contains("<h3") && !body.contains("<h4"));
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
        assert!(html.contains(&format!("<strong>{}</strong>", class.name)), "{}", class.name);
        for m in &class.methods {
            assert!(html.contains(&format!("{}(", m.name)), "{}.{}", class.name, m.name);
        }
    }
    for e in &api.enums {
        assert!(html.contains(&format!("<strong>{}</strong> is one of", e.name)), "{}", e.name);
    }
    assert!(html.contains("<code>SyncClient.connect(service: string, login: string)</code>"));
    assert!(html.contains("a list of <code>StorageObjectInfo</code>, or a <code>SyncError</code>"));
}

#[test]
fn the_sdk_api_tables_show_the_whole_surface_with_its_types_and_say_what_a_type_means() {
    let html = sdk_page();
    // a time is a whole number, an optional value ends in `?`, a list of strings is `strings`
    assert!(html.contains("<code>.restore_as_of(path: string, time: i64)</code>"));
    assert!(html.contains("<code>.list_page(prefix: string, continuation: string?, max_keys: u32)</code>"));
    assert!(html.contains("<code>.pin(paths: strings, on: bool)</code>"));
    assert!(html.contains("<code>modified: i64?</code>"));
    assert!(html.contains("<code>objects: list StorageObjectInfo</code>"));
    // a call that returns a value that is no class
    assert!(html.contains("<td><code>strings</code>, or a <code>SyncError</code></td>"));
    assert!(html.contains("<td><code>bool</code></td>"));
    // the error says what went wrong in two ways, and a call can be unsupported
    assert!(html.contains("<code>kind: SyncErrorKind</code>"));
    assert!(html.contains("<strong>SyncErrorKind</strong> is one of"));
    assert!(html.contains("unsupported calls return kind <code>Unsupported</code>"), "a call that a drive does not offer says so");
    for sentence in [
        "A type ending in",
        "is a list of strings",
        "is a byte buffer",
        "whole Unix seconds since 1970-01-01",
    ] {
        assert!(html.contains(sentence), "`{sentence}` is not in the API section");
    }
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
        "Any 2 dead disks",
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
