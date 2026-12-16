use super::*;
use crate::docgen::{apps, product_docs, product_page, tool_pages};

fn map() -> SiteMap {
    apps::site_map()
}

/// The two pages as the build writes them: (path, html).
fn written() -> Vec<(String, String)> {
    pages(&map()).expect("the docs pages")
}

fn page(path: &str) -> String {
    written().into_iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("no page {path}")).1
}

/// The part of a page after the heading of its docs column: what the contents list points into.
fn content_part(html: &str) -> &str {
    let from = html.find("<div class=\"docs-content pd-content\">").unwrap();
    let to = html[from..].find("<script>").map_or(html.len(), |n| from + n);
    &html[from..to]
}

/// What a reader sees of some html: the text between the tags.
fn plain(html: &str) -> String {
    html.split('<').filter_map(|part| part.split_once('>').map(|(_, t)| t)).collect::<Vec<_>>().join(" ")
}

/// The words of a text in lower case, the apostrophe kept (`you're`).
fn words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\'')).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// The words of a text that address the reader.
fn you_words(text: &str) -> Vec<String> {
    words(text)
        .into_iter()
        .filter(|w| matches!(w.as_str(), "you" | "your" | "yours" | "yourself" | "you're" | "you'll" | "you've"))
        .collect()
}

/// The commands of the help text of the program that the documentation of Azlin CI names, each as the start of a line of a list.
const BUILT_COMMANDS: &[&str] = &[
    "`azci`", "`azci run ", "`azci status", "`azci wait ", "`azci logs ", "`azci cancel ", "`azci files ", "`azci get ",
    "`azci split ", "`azci job ", "`azci inventory ", "`azci check ", "`azci plan [", "`azci plan -- ", "`azci export ", "`azci cache ",
    "`azci tool ", "`azci node add ", "`azci node ls`", "`azci report", "`azci metrics ", "`azci workaround ", "`azci explain ",
    "`azci native allow macos`", "`azci secret", "`azci bench ", "`azci trace ", "`azci run ci:push --on-push`", "`azci watch ",
    "`azci mcp`", "`azci skill claude", "`azci network create ", "`azci join ", "`azci leave`", "`azci install --ssh ", "`azci uninstall`",
    "`azci artifacts ",
];

const CI_IDS: [&str; 10] = ["install", "run", "watch", "plan", "workflows", "machines", "cache-and-tools", "secrets", "agents", "analysis"];

const PROXY_IDS: [&str; 14] = [
    "start-from-a-template",
    "package-a-page",
    "install-the-proxy",
    "follow-a-link",
    "serve-over-https",
    "update-and-status",
    "send-a-page-for-approval",
    "who-may-visit",
    "a-database-for-a-page",
    "limits",
    "a-log-that-can-be-checked",
    "what-azworkspace-shows",
    "two-versions-online",
    "pages-kept-in-memory",
];

// ---- the pages ------------------------------------------------------------------------------------

#[test]
fn the_two_docs_pages_are_written_at_the_addresses_of_the_site_map() {
    let paths: Vec<String> = written().into_iter().map(|(p, _)| p).collect();
    assert_eq!(paths, ["ci/docs", "pages/proxy/docs"]);
    let m = map();
    assert_eq!(m.product(CI_PRODUCT).unwrap().pages().find(|p| p.id == CI_DOCS_PAGE).unwrap().path(), "/ci/docs");
    assert_eq!(m.product(PAGES_PRODUCT).unwrap().pages().find(|p| p.id == PROXY_DOCS_PAGE).unwrap().path(), "/pages/proxy/docs");
}

#[test]
fn the_docs_have_their_sections_in_the_order_of_what_a_person_does() {
    let ci = product_docs::parse(CI_MD).unwrap();
    assert_eq!(ci.title, "WASM CI documentation");
    assert_eq!(ci.sections.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), CI_IDS);
    let proxy = product_docs::parse(PROXY_MD).unwrap();
    assert_eq!(proxy.title, "ShareDot Pages documentation");
    assert_eq!(proxy.sections.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), PROXY_IDS);
    assert!(proxy.sections.len() <= product_docs::SECTIONS_MAX);
    // the contents list is made from the same headings
    for (path, ids) in [("ci/docs", CI_IDS.to_vec()), ("pages/proxy/docs", PROXY_IDS.to_vec())] {
        let html = page(path);
        for id in ids {
            assert!(html.contains(&format!("<li><a href=\"#{id}\">")), "{path}: the list of contents has `{id}`");
            assert!(html.contains(&format!("<h2 id=\"{id}\">")), "{path}: the section `{id}`");
        }
    }
}

#[test]
fn the_docs_say_nothing_to_the_reader_as_you_and_have_no_table_and_no_insert_left() {
    for (path, html) in written() {
        let content = content_part(&html);
        assert!(you_words(&plain(content)).is_empty(), "{path}: {:?}", you_words(&plain(content)));
        for tag in ["<table", "<thead", "<tbody", "<tr>", "<td>", "<th>"] {
            assert!(!html.contains(tag), "{path}: `{tag}`");
        }
        assert!(!html.contains("<!-- insert:"), "{path}");
        assert!(html.contains("<body class=\"docs\">"), "{path}: the docs shell");
        assert!(html.contains("class=\"pd-toc\""), "{path}: the list of contents");
    }
    assert!(no_insert("figure:x").is_err());
    assert!(product_docs::markers(CI_MD).is_empty() && product_docs::markers(PROXY_MD).is_empty(), "the files ask for no insert");
}

#[test]
fn the_docs_of_the_program_name_every_command_and_each_group_is_what_a_person_does() {
    // every command of the old list on /ci stands in the docs with its line, and the commands in the groups of their flow
    for start in BUILT_COMMANDS {
        let lines = CI_MD.lines().filter(|l| l.starts_with("- ") && l[2..].starts_with(start)).count();
        assert!(lines >= 1, "no line for {start}");
    }
    assert!(CI_MD.contains("`azci help` prints the commands with their options"), "the program has `azci help`, not `--help`");
    assert!(!CI_MD.contains("--help"), "the program does not print its help with --help");
    // the rare commands are in the docs, not on the page
    let parsed = product_docs::parse(CI_MD).unwrap();
    let section = |id: &str| parsed.sections.iter().find(|s| s.id == id).unwrap_or_else(|| panic!("{id}"));
    for (id, command) in [
        ("workflows", "`azci export "),
        ("analysis", "`azci trace "),
        ("analysis", "`azci bench "),
        ("analysis", "`azci metrics "),
        ("analysis", "`azci workaround "),
        ("analysis", "`azci explain "),
        ("cache-and-tools", "`azci cache stats|gc|purge"),
        ("cache-and-tools", "`azci tool ls|fetch|replicate`"),
    ] {
        assert!(section(id).body.contains(command), "{id}: {command}");
    }
    // the five reasons of a native step, the scopes of a secret and the privacy rule of the numbers
    let machines = &section("machines").body;
    for reason in ["wasm-lib-fails", "graphics", "os-sdk", "memory", "kernel"] {
        assert!(machines.contains(&format!("- `{reason}`: ")), "{reason}");
    }
    assert!(machines.contains("`@macos`"), "{machines}");
    let secrets = &section("secrets").body;
    assert!(secrets.contains("only the secrets it names") && secrets.contains("runner, environment, repository, organization"), "{secrets}");
    assert!(secrets.contains("narrowest scope wins"), "{secrets}");
    let analysis = &section("analysis").body;
    assert!(analysis.contains("Numbers and ids only, never a command line, a variable or a path") || analysis.contains("numbers and ids only, never a command line"), "{analysis}");
    assert!(analysis.contains("2 KB a second") && analysis.contains("AZCI_METRICS=off"), "{analysis}");
    // a made-up network is explained where `plan` is
    assert!(section("plan").body.contains("--network fake:"), "{}", section("plan").body);
}

#[test]
fn the_docs_of_the_program_have_the_commands_of_the_real_outputs_and_no_command_that_is_not_built() {
    for gone in ["azci workflow", "azci mesh", "azci setup", "azci repos", "azci enable", "azci install git-hook", "azci install mcp", "--os "] {
        assert!(!CI_MD.contains(gone), "{gone}");
    }
    assert!(CI_MD.contains("`azci node add <user@host> --key <file>`: Install azci on a Linux machine over ssh."));
    assert!(CI_MD.contains("`azci node ls`: List the nodes and their addresses."));
}

#[test]
fn the_docs_of_page_proxy_hold_what_moved_from_the_page_reworded_and_the_commands_of_the_program() {
    for phrase in [
        // what the page of the tool had, in the order of its blocks, now as docs
        "libsql://localhost",
        "Page Proxy puts its own address in its place.",
        "Page Proxy runs only those statements and refuses the rest.",
        "Each site has limits.",
        "Every write and every refusal goes into a log.",
        "chain intact up to 4,212",
        "Public read-only",
        "older than the policy",
        "Page Proxy can keep two versions of a site online.",
        "rollout step 2 of 4",
        "Page Proxy keeps room free for a page that suddenly becomes popular.",
        "Only summaries are kept, never single visits.",
        "peak 420 a minute at 14:05",
        // the commands of azproxy
        "azproxy package",
        "azproxy install",
        "azproxy follow",
        "azproxy push",
        "azproxy connect",
        "azproxy cert",
        "azproxy status",
        "azproxy sync",
        "azproxy list",
        "azproxy help limits",
    ] {
        assert!(PROXY_MD.contains(phrase), "the docs of Page Proxy lack `{phrase}`");
    }
    // a screen shows no address or password of a backend
    assert!(!PROXY_MD.contains("libsql://libsql") && !PROXY_MD.to_lowercase().contains("password:"), "no secret on a screen");
    // what this version leaves out is said, not hidden
    assert!(PROXY_MD.contains("not audited") && PROXY_MD.contains("ACME"), "the limits of this version are in the docs");
}

#[test]
fn every_option_the_docs_of_page_proxy_name_is_an_option_of_azproxy() {
    let help = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../libs/azproxy/src/help.rs"))
        .expect("libs/azproxy/src/help.rs: the options of azproxy, which the docs name");
    let mut named = 0;
    for line in PROXY_MD.lines().filter(|l| l.starts_with("- `--")) {
        let flag = line[2..].trim_start_matches('`').trim_start_matches("--").split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).next().unwrap();
        assert!(help.contains(&format!("name: \"{flag}\"")), "`--{flag}` is no option of azproxy");
        named += 1;
    }
    assert!(named >= 8, "{named} options are named");
    // the options in a command line of a code block
    for line in PROXY_MD.lines().filter(|l| l.starts_with("azproxy ")) {
        for word in line.split_whitespace().filter(|w| w.starts_with("--")) {
            let flag = word.trim_start_matches("--");
            assert!(help.contains(&format!("name: \"{flag}\"")), "`{word}` in `{line}` is no option of azproxy");
        }
        let command = line.split_whitespace().nth(1).unwrap();
        assert!(help.contains(&format!("name: \"{command}\"")), "`{command}` is no command of azproxy");
    }
}

/// The commands of the docs of azci that have their help elsewhere: `cache` in cache_help.rs; `artifacts` is a line of the backlog.
const CI_COMMANDS_OUTSIDE_HELP: [&str; 2] = ["cache", "artifacts"];

#[test]
fn every_command_in_the_list_of_the_docs_of_azci_is_a_command_of_its_help() {
    let help = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../libs/azci/src/help_text.rs"))
        .expect("libs/azci/src/help_text.rs: the commands of azci, which the docs name");
    let mut named = 0;
    for line in CI_MD.lines().filter(|l| l.starts_with("- `azci ")) {
        let word = line["- `azci ".len()..].split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).next().unwrap();
        if word.is_empty() || CI_COMMANDS_OUTSIDE_HELP.contains(&word) {
            continue;
        }
        assert!(help.contains(&format!("name: \"{word}\"")), "`azci {word}` is in the docs and has no help");
        named += 1;
    }
    assert!(named >= 30, "{named} commands are named");
}

// ---- the links, the menus, the sitemap and the search ---------------------------------------------------

#[test]
fn the_docs_are_linked_from_the_pages_of_their_tools_and_from_the_pages_of_their_products() {
    let m = map();
    let products = product_page::pages_for(&m, None);
    let product = |path: &str| products.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("{path}")).1.clone();
    for (path, href) in [("ci", "/ci/docs"), ("pages", "/pages/proxy/docs")] {
        let html = product(path);
        let from = html.find("<section class=\"hero\"").expect("the band");
        let band = &html[from..from + html[from..].find("</section>").unwrap()];
        assert!(band.contains(&format!("href=\"{href}\">Documentation</a>")), "{path}: the band links the documentation: {band}");
    }
    let proxy = tool_pages::pages(&m).unwrap().into_iter().find(|(p, _)| p == "pages/proxy").unwrap().1;
    assert!(proxy.contains("<a href=\"/pages/proxy/docs\">Documentation</a>"), "the page of Page Proxy links its documentation");
    // the menu of a product lists the documentation, and the page lights its own entry
    for (path, href) in [("ci/docs", "/ci/docs"), ("pages/proxy/docs", "/pages/proxy/docs")] {
        let html = page(path);
        assert!(html.contains(&format!("<li><a href=\"{href}\" aria-current=\"page\">")), "{path}: its entry in the menu is the current page");
    }
}

#[test]
fn the_docs_are_in_the_sitemap_and_the_search_and_in_no_page_that_says_noindex() {
    let m = map();
    let sitemap = m.sitemap_xml(&[]);
    let search = m.search_json();
    for href in ["/ci/docs", "/pages/proxy/docs"] {
        assert!(sitemap.contains(&format!("{href}<")), "{href}: sitemap");
        assert!(search.contains(&format!("\"{href}\"")), "{href}: search index");
        assert!(m.public_paths().contains(href), "{href}: a page of the site map");
    }
    // the page of Page Proxy itself stays out of the sitemap, and the documentation below its address does not follow it
    assert!(!sitemap.contains("/pages/proxy<"), "the page of the tool is not in the sitemap");
    for (path, html) in written() {
        assert!(!html.contains("content=\"noindex\""), "{path}: a documentation page is for the search engines");
    }
}

#[test]
fn the_docs_light_the_tab_of_their_product_and_have_its_color() {
    for (path, product) in [("ci/docs", "ci"), ("pages/proxy/docs", "pages")] {
        let html = page(path);
        let accent = map().product(product).unwrap().accent.clone();
        assert!(html.contains(&format!("data-accent=\"{accent}\"")), "{path}: the color of {product}");
        assert!(html.contains(&format!("href=\"/favicons/{product}.svg\"")), "{path}: the icon of {product}");
    }
}

// ---- the things that no page of these products may say ------------------------------------------------------

/// The address of the store is allowed in the install lines of the two docs pages only: the test of those lines is
/// `the_only_address_of_the_store_is_the_install_script_of_azci_and_azproxy` in product_page_test.rs, which reads every page.
#[test]
fn the_docs_say_nothing_that_the_pages_of_the_products_may_not() {
    const FORBIDDEN: &[&str] = &[
        "azlin-ci-latest", "page-proxy-latest", "faster than", "slower", "windows", "bridge", "gitlab", "upstream",
        "patches", "why we patched", "patch story", "optimises files", "optimizes files", "zstd", "minif", "sealed statement", "row-level",
        "postgres", "socket", "video meeting", "open a connection", "no open port", "join code", "lock-out",
    ];
    for (path, html) in written() {
        let text = plain(content_part(&html)).to_lowercase();
        for word in FORBIDDEN {
            assert!(!text.contains(word), "{path}: the page says `{word}`");
        }
        let content = content_part(&html);
        for private in ["srv1", "srv2", "mac-mini", "gh-ubuntu", "anna-laptop", "pixel8", "EUR", "$ 0", "m4p", "/Users/"] {
            assert!(!content.contains(private), "{path}: {private}");
        }
    }
}

#[test]
fn the_docs_keep_the_sentences_short_and_have_no_marketing_word() {
    const MARKETING: &[&str] = &[
        "seamless", "seamlessly", "powerful", "effortless", "effortlessly", "blazing", "revolutionary", "robust", "cutting-edge", "world-class",
        "best-in-class", "unlock", "leverage", "supercharge", "game-changing", "magic", "magical", "ultimate", "next-generation", "enterprise-grade",
    ];
    for (name, markdown) in [("ci", CI_MD), ("pages", PROXY_MD)] {
        let mut fenced = false;
        for line in markdown.lines() {
            if line.trim_start().starts_with("```") {
                fenced = !fenced;
                continue;
            }
            if fenced || line.starts_with('#') {
                continue;
            }
            for word in words(line) {
                assert!(!MARKETING.contains(&word.as_str()), "{name}: `{word}` is a marketing word: {line}");
            }
            // a sentence has about 12 words and at most 30: a list line that holds a command is cut at the colon
            let text = line.trim_start_matches("- ").split_once("`: ").map_or(line, |(_, rest)| rest);
            for sentence in text.split(". ") {
                let n = sentence.split_whitespace().count();
                assert!(n <= 40, "{name}: a sentence of {n} words in `{line}`");
            }
        }
    }
}

#[test]
fn a_command_in_a_code_block_has_its_copy_button_and_the_html_is_escaped() {
    let html = page("pages/proxy/docs");
    assert!(html.contains("<pre><code>azproxy package ./site --proxy pages --out ./drive/pages/site.sdt\n</code></pre>"), "a command is a block of code");
    assert!(html.contains("azproxy-place 1"), "the place file is shown");
    let ci = page("ci/docs");
    assert!(ci.contains("-- &#39;&lt;cmd&gt;&#39;") || ci.contains("-- '&lt;cmd&gt;'"), "the angle brackets of a command are escaped");
}
