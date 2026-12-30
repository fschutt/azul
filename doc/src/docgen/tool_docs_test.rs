use std::collections::{BTreeMap, BTreeSet};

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

/// The Markdown of the docs of one product: the entry page and the guides below it (`doc/docs_pages/<family>/*.md`), as one text.
fn family_md(entry: &str, family: &str) -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs_pages").join(family);
    let mut files: Vec<_> = std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).map(|f| f.unwrap().path()).collect();
    files.sort();
    let mut all = entry.to_string();
    for file in files.iter().filter(|f| f.extension().is_some_and(|x| x == "md")) {
        all.push('\n');
        all.push_str(&std::fs::read_to_string(file).unwrap());
    }
    all
}

/// The Markdown of one guide of a family.
fn guide_md(family: &str, slug: &str) -> String {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs_pages").join(family).join(format!("{slug}.md"));
    std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()))
}

/// The commands of azci that its docs name, each as the start of a line of a list, on the entry page or in a guide.
const BUILT_COMMANDS: &[&str] = &[
    "`azci run ", "`azci status", "`azci wait ", "`azci logs ", "`azci cancel ", "`azci files ", "`azci split ", "`azci job ",
    "`azci inventory ", "`azci check ", "`azci plan [", "`azci export ", "`azci cache ", "`azci tool ", "`azci node add ", "`azci report",
    "`azci metrics ", "`azci explain ", "`azci secret", "`azci bench ", "`azci watch ", "`azci mcp`", "`azci skill claude", "`azci join ",
    "`azci leave`", "`azci install --ssh ", "`azci uninstall`", "`azci artifacts ",
];

// ---- the pages ------------------------------------------------------------------------------------

#[test]
fn the_entry_pages_start_with_what_it_is_a_first_run_and_the_guides() {
    for (md, base, family) in [(CI_MD, "/ci/docs", "ci"), (PROXY_MD, "/pages/proxy/docs", "pages")] {
        let parsed = product_docs::parse(md).unwrap();
        let ids: Vec<&str> = parsed.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(&ids[..3], ["what-it-is", "start-in-5-minutes", "guides"], "{base}");
        assert_eq!(ids.last(), Some(&"works-with"), "{base}");
        // every guide of the family is a line of the list, and every line of the list is a guide
        let guides = &parsed.sections[2].body;
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs_pages").join(family);
        let mut slugs = 0;
        for file in std::fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|x| x == "md")) {
            let slug = file.file_stem().unwrap().to_str().unwrap().to_string();
            assert!(guides.contains(&format!("]({base}/{slug})")), "{base}: the guide {slug} is not in the list");
            slugs += 1;
        }
        assert_eq!(guides.matches(&format!("]({base}/")).count(), slugs, "{base}: a line of the list has no guide");
    }
}

#[test]
fn the_docs_of_the_program_name_every_command_and_each_guide_has_what_a_person_looks_for() {
    let all = family_md(CI_MD, "ci");
    for start in BUILT_COMMANDS {
        let lines = all.lines().filter(|l| l.starts_with("- ") && l[2..].starts_with(start)).count();
        assert!(lines >= 1, "no line for {start}");
    }
    assert!(CI_MD.contains("`azci help` prints every command"), "the entry page says where the full list is");
    // the rare commands are in the guides
    for (slug, command) in [
        ("workflows", "`azci export "),
        ("reports", "`azci bench "),
        ("reports", "`azci metrics "),
        ("reports", "`azci explain "),
        ("cache", "`azci cache "),
        ("tools", "`azci tool "),
    ] {
        assert!(guide_md("ci", slug).contains(command), "{slug}: {command}");
    }
    // the five reasons of a native step, the scopes of a secret and the cost of the numbers
    let machines = guide_md("ci", "machines");
    for reason in ["wasm-lib-fails", "graphics", "os-sdk", "memory", "kernel"] {
        assert!(machines.contains(&format!("- `{reason}`: ")), "{reason}");
    }
    assert!(machines.contains("`@macos`"), "{machines}");
    let secrets = guide_md("ci", "secrets");
    assert!(secrets.contains("only the secrets it names") && secrets.contains("runner, environment, repository, organization"), "{secrets}");
    let reports = guide_md("ci", "reports");
    assert!(reports.contains("2 KB a second") && reports.contains("AZCI_METRICS=off"), "{reports}");
}

#[test]
fn the_docs_of_the_program_have_the_commands_of_the_real_outputs_and_no_command_that_is_not_built() {
    let all = family_md(CI_MD, "ci");
    for gone in ["azci workflow", "azci setup", "azci repos", "azci enable", "azci install git-hook", "azci install mcp", "--os "] {
        assert!(!all.contains(gone), "{gone}");
    }
    assert!(all.contains("`azci node add <user@host> --key <file>`: Install azci on a Linux machine over ssh."));
    assert!(all.contains("`azci node ls`: List the nodes and their addresses."));
    // the commands of the network of your own machines, of the forge nodes and of the credits
    for start in ["- `azci mesh ls`", "- `azci node accept ", "- `azci forge add ", "- `azci credits topup ", "- `azci advise "] {
        assert!(all.lines().any(|l| l.starts_with(start)), "no line for {start}");
    }
}

#[test]
fn every_option_the_docs_of_page_proxy_name_is_an_option_of_azproxy() {
    let help = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../libs/azproxy/src/help.rs"))
        .expect("libs/azproxy/src/help.rs: the options of azproxy, which the docs name");
    let mut named = 0;
    let all = family_md(PROXY_MD, "pages");
    for line in all.lines().filter(|l| l.starts_with("- `--")) {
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
    let all = family_md(CI_MD, "ci");
    for line in all.lines().filter(|l| l.starts_with("- `azci ")) {
        let word = line["- `azci ".len()..].split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).next().unwrap();
        if word.is_empty() || CI_COMMANDS_OUTSIDE_HELP.contains(&word) {
            continue;
        }
        assert!(help.contains(&format!("name: \"{word}\"")), "`azci {word}` is in the docs and has no help");
        named += 1;
    }
    assert!(named >= 30, "{named} commands are named");
}

/// What the help of azci says of each command: its name, with `cache ` before the ones of cache_help.rs, and every word and option of
/// its usage lines, its examples and its list of flags.
fn azci_help() -> BTreeMap<String, BTreeSet<String>> {
    let words = |text: &str| -> BTreeSet<String> { text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).filter(|w| !w.is_empty()).map(str::to_string).collect() };
    let mut out = BTreeMap::new();
    for (file, before, flag_is) in [("help_text.rs", "", ": Flag = (\""), ("cache_help.rs", "cache ", ": Flag = flag(\"")] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../libs/azci/src").join(file);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        // `const JSON: Flag = ("--json", ...)`: a command names the flag by the constant
        let shared: Vec<(&str, &str)> = text
            .lines()
            .filter_map(|line| line.strip_prefix("const ")?.split_once(flag_is))
            .filter_map(|(name, rest)| Some((name, rest.split('"').next()?)))
            .collect();
        for block in text.split("{\n        name: \"").skip(1) {
            let name = block.split('"').next().unwrap();
            let mut said = words(block);
            let named: Vec<String> = shared.iter().filter(|(constant, _)| said.contains(*constant)).map(|(_, flag)| (*flag).to_string()).collect();
            said.extend(named);
            out.insert(format!("{before}{name}"), said);
        }
    }
    out
}

/// The command lines of azci in a page: the lines of its code blocks, with or without a prompt, and what stands between backticks.
fn azci_lines(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut is_code = false;
    for line in text.lines() {
        if line.starts_with("```") {
            is_code = !is_code;
        } else if is_code {
            let line = line.trim();
            out.extend(Some(line.strip_prefix("$ ").unwrap_or(line)).filter(|l| l.starts_with("azci ")).map(str::to_string));
        } else {
            out.extend(line.split('`').skip(1).step_by(2).filter(|l| l.starts_with("azci ")).map(str::to_string));
        }
    }
    out
}

/// What azci does not know in a command line. `None`: its help has the command, its second word and every option.
fn unknown_to_azci(help: &BTreeMap<String, BTreeSet<String>>, line: &str) -> Option<String> {
    // what follows ` -- ` is the command of the job, and what follows ` # ` is a comment
    let own = line.split(" -- ").next().unwrap_or(line).split(" #").next().unwrap_or(line);
    let words: Vec<&str> = own.split_whitespace().skip(1).collect();
    // a word of azci has no digit; the code of a job has some (`h86-vbn3-664`)
    let is_word = |w: &str| w.starts_with(|c: char| c.is_ascii_lowercase()) && w.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    let first = words.first().filter(|w| is_word(w))?;
    let second = words.get(1).filter(|w| is_word(w));
    let both = second.map(|second| format!("{first} {second}"));
    let (said, is_whole) = match both.as_ref().and_then(|both| help.get(both)) {
        Some(said) => (said, true),
        None => match help.get(*first) {
            Some(said) => (said, false),
            None if *first == "cache" && second.is_none() => return None,
            None => return Some(format!("no command {}", both.as_deref().filter(|_| *first == "cache").unwrap_or(first))),
        },
    };
    if let Some(second) = second.filter(|second| !is_whole && !said.contains(**second)) {
        return Some(format!("no word {second} after {first}"));
    }
    words.iter().flat_map(|w| w.split(['[', ']', '|', ','])).filter(|w| w.starts_with('-') && w.len() > 1).find(|w| !said.contains(*w)).map(|flag| format!("no option {flag}"))
}

/// Somebody copies a line of the site into a terminal: azci has to know it. `azci accept NAME` stood on a page and wants a code too.
#[test]
fn azci_knows_every_command_line_that_the_site_shows() {
    let help = azci_help();
    assert!(help.len() >= 70, "{} commands were read from the help", help.len());
    let doc = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |file: &str| std::fs::read_to_string(doc.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let mut lines = azci_lines(&family_md(CI_MD, "ci"));
    lines.extend(azci_lines(&read("docs_pages/workspace/ci-runners.md")));
    // the steps of the pages /ci and of the install page: one string for each line of a terminal
    for file in ["product_pages.toml", "tool_pages.toml"] {
        let text = read(file);
        let typed = text.lines().map(|l| l.trim().trim_end_matches(',').trim_matches('"')).map(|l| l.strip_prefix("$ ").unwrap_or(l));
        lines.extend(typed.filter(|l| l.starts_with("azci ")).map(str::to_string));
    }
    let wrong: Vec<String> = lines.iter().filter_map(|line| unknown_to_azci(&help, line).map(|why| format!("`{line}`: {why}"))).collect();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    assert!(lines.len() >= 300, "{} lines were found", lines.len());

    // the check finds what it is for
    for line in ["azci requests", "azci node hello", "azci run --fast ci:push", "azci cache wash"] {
        assert!(unknown_to_azci(&help, line).is_some(), "{line}");
    }
    assert_eq!(unknown_to_azci(&help, "azci run --node box -- 'cargo test --fast'"), None);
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
    for (path, href) in [("ci/docs", "/ci/docs"), ("pages/proxy/docs", "/pages/proxy/docs"), ("workspace/docs", "/workspace/docs")] {
        let html = page(path);
        assert!(html.contains(&format!("<li><a href=\"{href}\" aria-current=\"page\">")), "{path}: its entry in the menu is the current page");
    }
}

#[test]
fn the_docs_are_in_the_sitemap_and_the_search_and_in_no_page_that_says_noindex() {
    let m = map();
    let sitemap = m.sitemap_xml(&[]);
    let search = m.search_json();
    for href in ["/ci/docs", "/pages/proxy/docs", "/workspace/docs"] {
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
fn a_command_in_a_code_block_has_its_copy_button_and_the_html_is_escaped() {
    let html = page("pages/proxy/docs");
    assert!(html.contains("<pre><code>curl -fsSL https://proxy.azlin.io/install.sh | bash\n</code></pre>"), "a command is a block of code");
    assert!(html.contains("azproxy package my-site my-site.sdt\n"), "the first page is packaged in the first run");
    let ci = page("ci/docs");
    assert!(ci.contains("-- &#39;&lt;cmd&gt;&#39;") || ci.contains("-- '&lt;cmd&gt;'"), "the angle brackets of a command are escaped");
}

#[test]
fn the_docs_of_azworkspace_follow_the_screens_and_show_their_flow() {
    let parsed = product_docs::parse(WORKSPACE_MD).unwrap();
    let ids: Vec<&str> = parsed.sections.iter().map(|s| s.id.as_str()).collect();
    for id in ["quick-start", "domains-and-dns", "mail", "servers", "people-and-groups", "ssh-keys", "updates-and-versions", "reference"] {
        assert!(ids.contains(&id), "no section `{id}`: {ids:?}");
    }
    assert!(WORKSPACE_MD.contains("](/docs-flow/workspace/"), "the page shows a flow diagram");
    // the page lists the sidebar as the app does: `name: "azworkspace-section-pages"` in its table is the line `- Websites:`
    let app = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../apps/workspace");
    let read = |file: &str| std::fs::read_to_string(app.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    let (table, words) = (read("src/ws_nav.rs"), read("resources/en.ftl"));
    let sections: Vec<&str> = table
        .lines()
        .filter_map(|line| line.trim().strip_prefix("name: \"azworkspace-section-")?.strip_suffix("\","))
        .map(|section| words.lines().find_map(|line| line.strip_prefix(&format!("azworkspace-section-{section} = "))).unwrap_or_else(|| panic!("no words for {section}")))
        .collect();
    assert!(sections.len() > 5, "the sections of the sidebar: {sections:?}");
    let (_, list) = WORKSPACE_MD.split_once("\n## The sections\n").expect("the part The sections");
    let listed: Vec<&str> = list.lines().skip_while(|line| !line.starts_with("- ")).map_while(|line| line.strip_prefix("- ")?.split_once(':')).map(|(name, _)| name).collect();
    assert_eq!(listed, sections, "the sidebar has these sections in this order");
}
