use super::*;
use crate::docgen::heading_scale_test::{FLORA, LANDING};

fn map() -> SiteMap {
    SiteMap::embedded()
}

fn page(product: &str) -> String {
    let m = map();
    let data = embedded()
        .into_iter()
        .find(|d| d.product == product)
        .unwrap();
    page_html_with_hero_media(
        m.product(product).unwrap(),
        data.intro.as_deref(),
        &data.features,
        &data.buttons,
        data.hero_title.as_deref(),
        &data.hero_terminal,
        data.hero_diagram.as_deref(),
        headline_of(product).as_deref(),
    )
}

fn data_of(product: &str) -> PageData {
    embedded().into_iter().find(|d| d.product == product).unwrap_or_else(|| panic!("{product}"))
}

/// The page as `pages` writes it.
fn written(product: &str) -> String {
    let map = map();
    let all = pages(&map);
    all.iter().find(|(p, _)| p == product).unwrap_or_else(|| panic!("{product}")).1.clone()
}

fn feature(name: &str, text: &str) -> Feature {
    Feature {
        name: name.to_string(),
        text: text.to_string(),
        image: None,
        code: None,
        ..Feature::default()
    }
}

#[test]
fn the_data_of_the_pages_is_valid() {
    let problems = parse(EMBEDDED).err().unwrap_or_default();
    assert!(problems.is_empty(), "doc/product_pages.toml: {problems:#?}");
}

#[test]
fn the_unshipped_products_get_a_page_at_the_address_of_the_site_map() {
    let paths: Vec<String> = pages(&map()).into_iter().map(|(path, _)| path).collect();
    // ShareDot Pages is public since 2026-12-07, so its page is written with the others.
    assert_eq!(paths, ["ci", "storage", "sdk", "pages"]);
}

#[test]
fn a_feature_has_no_planned_label_and_the_stylesheet_has_no_rule_for_one() {
    let html = feature_blocks_html(&[feature("A", "One sentence.")]);
    assert!(!html.contains("pf-status") && !html.contains("Status:"), "{html}");
    assert!(!FLORA.contains(".pf-status"), "the rule of the label is gone");
}

#[test]
fn a_feature_may_carry_a_picture_and_code() {
    let mut f = feature("With extras", "Shows a picture and code.");
    f.image = Some(Image {
        src: "/shots/a.webp".into(),
        alt: "The window".into(),
        width: 640,
        height: 400,
    });
    f.code = Some("<pre><code>let a = 1;</code></pre>".into());
    let html = feature_sections_html(&[f], "Features");
    assert!(html.contains("<img class=\"pf-shot\" src=\"/shots/a.webp\" alt=\"The window\" width=\"640\" height=\"400\" loading=\"lazy\">"), "{html}");
    assert!(
        html.contains("<pre><code>let a = 1;</code></pre>"),
        "{html}"
    );
}

#[test]
fn text_is_escaped() {
    let html = feature_blocks_html(&[feature("A & B", "x < y.")]);
    assert!(
        html.contains("<h2>A &amp; B</h2>") && html.contains("x &lt; y."),
        "{html}"
    );
}

// ---- the checks of the data ------------------------------------------------------------------

fn broken(extra: &str) -> Vec<String> {
    parse(&format!("[[page]]\nproduct = \"ci\"\n{extra}"))
        .err()
        .unwrap_or_default()
}

#[test]
fn a_feature_is_one_to_three_short_sentences() {
    let three = "[[page.feature]]\nname = \"A\"\ntext = \"One. Two. Three.\"\n";
    assert!(broken(three).is_empty(), "{:?}", broken(three));
    let four = "[[page.feature]]\nname = \"A\"\ntext = \"One. Two. Three. Four.\"\n";
    assert!(broken(four).iter().any(|p| p.contains("3 short sentences")));
    let long = format!(
        "[[page.feature]]\nname = \"A\"\ntext = \"{}.\"\n",
        "word ".repeat(41).trim()
    );
    assert!(broken(&long).iter().any(|p| p.contains("40 words")));
}

// ---- ShareDot Pages: a public product, planned like WASM CI --------------------------------------
//
// Until 2026-12-07 ShareDot Pages was hidden, and the tests of this part checked that it left no
// trace. The owner made it public, the same as WASM CI. The rule these tests pin changed on
// purpose: they now say what is true. The mechanism that hides a product whose pages are all
// planned is still there, and is still tested.

/// The text of the site map with the line `planned = true` back on the page of ShareDot Pages.
fn map_with_pages_hidden() -> crate::docgen::site_map::SiteMap {
    let text = include_str!("../../site_map.toml");
    // the overview, its documentation and the page of its tool: a product is hidden when all its pages are planned
    let hidden_text = text
        .replace("href = \"/pages\"\n", "href = \"/pages\"\nplanned = true\n")
        .replace("href = \"/pages/proxy/docs\"\n", "href = \"/pages/proxy/docs\"\nplanned = true\n")
        .replace("href = \"/pages/proxy\"\n", "href = \"/pages/proxy\"\nplanned = true\n");
    assert_ne!(text, hidden_text, "the page of ShareDot Pages is where this test looks for it");
    crate::docgen::site_map::SiteMap::parse(&hidden_text).expect("the map is valid")
}

#[test]
fn a_page_names_a_product_of_the_site_map() {
    let problems = parse("[[page]]\nproduct = \"nowhere\"\n").unwrap_err();
    assert!(
        problems.iter().any(|p| p.contains("does not have")),
        "{problems:?}"
    );
}

#[test]
fn a_status_key_is_refused_with_a_message_that_says_what_to_do() {
    for status in ["planned", "soon"] {
        let odd = format!("[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nstatus = \"{status}\"\n");
        let problems = broken(&odd);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("`A` has a `status` key") && problems[0].contains("no \"planned\" label") && problems[0].contains("Remove the line"),
            "{problems:?}"
        );
    }
    // The key is refused whichever page and feature carries it, and the others are not touched.
    let two = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\n[[page.feature]]\nname = \"B\"\ntext = \"Two.\"\nstatus = \"planned\"\n";
    let problems = broken(two);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("`B` has a `status` key") && problems[0].contains("page of `ci`"), "{problems:?}");
}

#[test]
fn a_headline_key_in_a_page_is_refused_because_the_headlines_have_a_file() {
    let problems = broken("headline = \"Run it\"\n");
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("doc/page_headlines.toml"), "{problems:?}");
}

#[test]
fn a_picture_needs_a_description_and_a_size() {
    let odd = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\n[page.feature.image]\nsrc = \"/a.webp\"\nalt = \"\"\nwidth = 0\nheight = 1\n";
    assert!(broken(odd)
        .iter()
        .any(|p| p.contains("needs a description and a size")));
}

#[test]
fn an_unknown_key_is_refused() {
    let odd = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nflavour = \"x\"\n";
    assert!(broken(odd).iter().any(|p| p.contains("not readable")));
}

/// The text is public. These are the kinds of words that belong to private planning notes.
#[test]
fn the_text_names_no_price_no_security_design_and_no_internal_name() {
    let mut text = String::new();
    for data in embedded() {
        for f in &data.features {
            text.push_str(&format!("{} {} ", f.name, f.text));
        }
    }
    let text = text.to_lowercase();
    let words: std::collections::BTreeSet<&str> = text
        .split(|c: char| !c.is_alphanumeric() && c != '/')
        .filter(|w| !w.is_empty())
        .collect();
    for word in [
        "price",
        "prices",
        "pricing",
        "euro",
        "eur",
        "raft",
        "quic",
        "wireguard",
        "azlin/1",
        "azlinfs",
        "libazlinfs",
        "sev",
        "snp",
        "gbit",
        "terabyte",
        "tb",
        "wasmer",
    ] {
        assert!(!words.contains(word), "the public text contains `{word}`");
    }
    for phrase in ["$", "€", "per month", "zero-knowledge"] {
        assert!(
            !text.contains(phrase),
            "the public text contains `{phrase}`"
        );
    }
}

// ---- items, a flag and buttons ----------------------------------------------------------------

#[test]
fn a_block_may_list_items_under_its_text_and_carry_a_flag_beside_its_heading() {
    let mut f = feature("Prices", "One short sentence.");
    f.flag = Some("Preliminary".into());
    f.items = vec!["First tier: a line".into(), "Second tier: a line".into()];
    let html = feature_blocks_html(&[f]);
    assert!(html.contains("<h2>Prices <span class=\"pf-flag\">Preliminary</span></h2>"), "{html}");
    assert!(
        html.contains("<ul class=\"pf-items\">\n<li>First tier: a line</li>\n<li>Second tier: a line</li>\n</ul>"),
        "{html}"
    );
    let at = |n: &str| html.find(n).unwrap();
    assert!(at("<p>One short sentence.</p>") < at("pf-items"), "{html}");
    assert!(!feature_blocks_html(&[feature("A", "B.")]).contains("pf-items"));
}

#[test]
fn items_and_the_flag_are_checked() {
    let nine = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nitems = [\"a\",\"b\",\"c\",\"d\",\"e\",\"f\",\"g\",\"h\",\"i\"]\n";
    assert!(broken(nine).iter().any(|p| p.contains("at most 8 items")), "{:?}", broken(nine));
    let long = format!(
        "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nitems = [\"{}\"]\n",
        "word ".repeat(15).trim()
    );
    assert!(broken(&long).iter().any(|p| p.contains("at most 14 words")), "{:?}", broken(&long));
    let flag = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nflag = \"far too many words\"\n";
    assert!(broken(flag).iter().any(|p| p.contains("one or two words")));
    let fine = "[[page.feature]]\nname = \"A\"\ntext = \"One.\"\nflag = \"Preliminary\"\nitems = [\"a line\", \"another line\"]\n";
    assert!(broken(fine).is_empty(), "{:?}", broken(fine));
}

#[test]
fn the_buttons_stand_under_the_title_the_first_is_primary_and_they_are_checked() {
    let m = map();
    let product = m.product("storage").unwrap();
    let buttons = vec![
        Button { label: "Download ISO".into(), href: "/storage/iso".into() },
        Button { label: "Download AzCtl".into(), href: "https://example.org/azctl".into() },
    ];
    let html = page_html_with(product, &[], &buttons);
    assert!(
        html.contains("<p class=\"app-actions\"><a class=\"btn btn-primary\" href=\"/storage/iso\">Download ISO</a><a class=\"btn btn-secondary\" href=\"https://example.org/azctl\">Download AzCtl</a></p>"),
        "{html}"
    );
    assert!(html.find("hero-heading").unwrap() < html.find("app-actions").unwrap());
    assert!(!page_html(product, &[]).contains("app-actions"));
    let four = "[[page.button]]\nlabel = \"A\"\nhref = \"/a\"\n".repeat(4);
    assert!(broken(&four).iter().any(|p| p.contains("at most 3 buttons")));
    let bad = "[[page.button]]\nlabel = \"A\"\nhref = \"a\"\n";
    assert!(broken(bad).iter().any(|p| p.contains("must go to a path")));
    let empty = "[[page.button]]\nlabel = \"\"\nhref = \"/a\"\n";
    assert!(broken(empty).iter().any(|p| p.contains("one to four words")));
}

// ---- two columns: the words on one side, the picture or the code on the other ------------------

fn picture() -> Image {
    Image {
        src: "/shots/a.webp".into(),
        alt: "The window".into(),
        width: 640,
        height: 400,
    }
}

fn at(html: &str, needle: &str) -> usize {
    html.find(needle).unwrap_or_else(|| panic!("`{needle}` is not in\n{html}"))
}

#[test]
fn a_block_with_a_picture_is_a_section_of_the_example_kind_with_the_picture_in_the_second_column() {
    let mut f = feature("Images", "Every server boots the same image.");
    f.image = Some(picture());
    let html = feature_sections_html(&[f], "Features");
    assert!(html.starts_with("<section class=\"feature-section\" aria-label=\"Images\">\n<div class=\"container\">\n<div class=\"ui-example-grid pf-image-only\">"), "{html}");
    assert!(!html.contains("<li") && !html.contains("pf-list"), "no card of a list: {html}");
    // The words are in the first column, the picture in the second.
    let intro = at(&html, "<div class=\"feature-intro\">");
    let image = at(&html, "<div class=\"feature-image\">");
    assert!(intro < at(&html, "<h2 class=\"feature-title\">Images</h2>") && at(&html, "<h2 class=\"feature-title\">Images</h2>") < image, "{html}");
    assert!(!html.contains("pf-status"), "no label: {html}");
    assert!(html.contains("<div class=\"feature-image\">\n<div class=\"screenshot-wrapper\">\n<img class=\"pf-shot\" src=\"/shots/a.webp\" alt=\"The window\" width=\"640\" height=\"400\" loading=\"lazy\">\n</div>\n</div>"), "{html}");
    assert!(!html.contains("feature-code"), "{html}");
}

#[test]
fn a_block_with_code_puts_the_code_in_the_second_column_and_the_picture_under_the_words() {
    let mut f = feature("Restore", "Bring a file back.");
    f.code = Some("<pre>let a = 1;</pre>".into());
    let html = feature_sections_html(&[f.clone()], "Features");
    assert!(html.contains("<div class=\"ui-example-grid\">"), "the code is the second column, as on /ui: {html}");
    assert!(html.contains("<div class=\"feature-code\">\n<pre>let a = 1;</pre>\n</div>"), "{html}");
    assert!(!html.contains("pf-image-only") && !html.contains("feature-image"), "no slot for a picture that is not there: {html}");
    // With both, the picture stands under the words and the code beside them, as on /ui.
    f.image = Some(picture());
    let html = feature_sections_html(&[f], "Features");
    assert!(html.contains("<div class=\"ui-example-grid\">") && !html.contains("pf-image-only"), "{html}");
    assert!(at(&html, "feature-intro") < at(&html, "feature-image") && at(&html, "feature-image") < at(&html, "feature-code"), "{html}");
}

#[test]
fn a_block_without_a_picture_and_code_stays_one_plain_block() {
    let mut f = feature("Plain", "Only words.");
    f.items = vec!["One line".into()];
    let html = feature_blocks_html(&[f]);
    assert_eq!(
        html,
        "<li class=\"pf\">\n<h2>Plain</h2>\n<p>Only words.</p>\n<ul class=\"pf-items\">\n<li>One line</li>\n</ul>\n</li>\n"
    );
}


/// What the code column holds at the widest layout before a line scrolls sideways. A command has the
/// Copy button beside it, so it holds a little less. The lines of a made-up session are written to fit.
/// A line of real output stands as the program prints it, so it may be longer, up to the limit of a line.
const COLUMN_CHARS: usize = 64;
const COMMAND_CHARS: usize = 58;

/// The blocks of /ci whose session is an example: the command is real, the result is the one of a made-up project. The page
/// marks no difference: an example is an example. The other sessions are the real outputs of the program.
const MADE_UP_BLOCKS: [&str; 2] = ["Run a command", "Coding agents"];

#[test]
fn every_line_of_a_made_up_session_of_wasm_ci_fits_the_code_column_and_a_real_one_fits_the_limit_of_a_line() {
    let data = data_of("ci");
    for f in &data.features {
        let (command_max, line_max) = if MADE_UP_BLOCKS.contains(&f.name.as_str()) { (COMMAND_CHARS, COLUMN_CHARS) } else { (TERMINAL_CHARS_MAX, TERMINAL_CHARS_MAX) };
        for line in &f.terminal {
            let (len, max) = match line.strip_prefix("$ ") {
                Some(command) => (command.chars().count(), command_max),
                None => (line.chars().count(), line_max),
            };
            assert!(len <= max, "{}: `{line}` is {len} characters, the column holds {max}", f.name);
        }
    }
    for line in &data.hero_terminal {
        let (len, max) = match line.strip_prefix("$ ") {
            Some(command) => (command.chars().count(), COMMAND_CHARS),
            None => (line.chars().count(), COLUMN_CHARS),
        };
        assert!(len <= max, "the band: `{line}` is {len} characters, the column holds {max}");
    }
}

// ---- what the product is, under the title -------------------------------------------------------

/// The words are the owner's: the old blocks called "What <product> is" have moved into the band at
/// the top, unchanged.
const WASM_CI_IS: &str = "Build and test on the servers, desktops, and phones you already own, with cloud runners only as overflow.";
const SHAREDOT_PAGES_IS: &str = "Put static files or a client-side WebAssembly app in AzDrive to go live, with no server running your code.";

/// The band at the top of a page: from the title to the end of the hero section.
fn hero_of(html: &str) -> &str {
    let from = html.find("<section class=\"hero\"").expect("the hero");
    &html[from..from + html[from..].find("</section>").unwrap()]
}

#[test]
fn an_intro_is_one_or_two_short_sentences_and_a_page_may_go_without() {
    let map = map();
    let mut page = data_of("ci");
    page.intro = Some("One sentence. Two. Three sentences are too many.".to_string());
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("intro")));
    page.intro = Some("   ".to_string());
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("intro")));
    page.intro = None;
    assert!(!validate(&[page], &map).iter().any(|p| p.contains("intro")));
    assert!(!hero_of(&page_html(map.product("ci").unwrap(), &[])).contains("hero-subtitle"));
}

// ---- printed sessions ---------------------------------------------------------------------------

#[test]
fn hero_terminal_and_hero_title_are_validated_and_load_assets() {
    let map = map();
    let mut page = data_of("ci");
    page.hero_title = Some("Runner API".into());
    page.hero_terminal.clear();
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("requires hero_terminal")));
    page.hero_terminal = vec!["output first".into()];
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("starts with a command")));
    page.hero_terminal = (0..=TERMINAL_LINES_MAX).map(|i| format!("$ azci ls {i}")).collect();
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("lines of")));
    page.hero_terminal = vec!["$ azci ls".into()];
    page.hero_title = Some("way too many words here".into());
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("hero title")));
    // A page with only a hero terminal (and no feature blocks) still loads ui-landing.css and the copy script.
    let html = page_html_with_hero(
        map.product("ci").unwrap(),
        None,
        &[],
        &[],
        Some("Runner API"),
        &["$ azci nodes".into()],
    );
    assert!(html.contains("href=\"/ui-landing.css\""), "{html}");
    assert!(html.contains("window.AzulCopy = "), "{html}");
}

#[test]
fn a_session_is_one_panel_for_each_command_with_the_output_under_it() {
    let html = example_block::terminal_column_html(&[
        "$ azci wait".to_string(),
        "done: success".to_string(),
        "$ azci ls".to_string(),
    ]);
    assert!(html.starts_with("        <div class=\"term-stack\">\n"), "{html}");
    assert_eq!(html.matches("<div class=\"code-panel\" role=\"region\"").count(), 2, "one panel for each command: {html}");
    assert_eq!(html.matches("<span class=\"command\">").count(), 2, "{html}");
    assert_eq!(html.matches("<pre class=\"out\">").count(), 1, "only the first command has output: {html}");
    assert!(html.contains("aria-label=\"Command: azci wait\"") && html.contains("aria-label=\"Command: azci ls\""), "{html}");
    // Each panel closes before the next one opens, and the output stays in the panel of its command.
    let first = html.find("aria-label=\"Command: azci wait\"").unwrap();
    let second = html.find("aria-label=\"Command: azci ls\"").unwrap();
    let output = html.find("done: success").unwrap();
    assert!(first < html.find("azci wait</span>").unwrap() && html.find("azci wait</span>").unwrap() < output && output < second, "{html}");
    let escaped = example_block::terminal_column_html(&["$ echo <b>".to_string(), "a & b".to_string()]);
    assert!(escaped.contains("echo &lt;b&gt;") && escaped.contains("a &amp; b"), "{escaped}");
    assert!(escaped.contains("aria-label=\"Command: echo &lt;b&gt;\""), "{escaped}");
}

#[test]
fn every_command_keeps_its_copy_button_and_copies_it_without_the_prompt() {
    let html = example_block::terminal_column_html(&["$ azci run -- 'cargo test'".to_string(), "ok".to_string(), "$ azci ls".to_string()]);
    assert_eq!(html.matches("<button class=\"copy-btn\"").count(), 2, "{html}");
    assert!(html.contains("data-copy=\"azci run -- 'cargo test'\""), "no `$ ` in the copy: {html}");
    assert!(!html.contains("data-copy=\"$ "), "{html}");
    assert!(html.contains("aria-label=\"Copy: azci ls\""), "a name for each button: {html}");
}

#[test]
fn an_output_line_before_the_first_command_stays_in_the_first_panel_and_a_session_without_a_command_is_one_panel() {
    let html = example_block::terminal_column_html(&["lead".to_string(), "$ azci ls".to_string(), "row".to_string()]);
    assert_eq!(html.matches("class=\"code-panel\"").count(), 1, "{html}");
    assert!(html.find("lead").unwrap() < html.find("azci ls</span>").unwrap(), "above its command: {html}");
    assert!(html.find("azci ls</span>").unwrap() < html.find("row").unwrap(), "{html}");
    let only = example_block::terminal_column_html(&["just output".to_string()]);
    assert_eq!(only.matches("class=\"code-panel\"").count(), 1, "{only}");
    assert!(only.contains("aria-label=\"Terminal output\"") && only.contains("just output") && !only.contains("copy-btn"), "{only}");
    assert!(example_block::terminal_column_html(&[]).contains("term-stack"));
}

#[test]
fn the_session_of_the_hero_and_of_every_feature_of_wasm_ci_has_a_panel_for_each_command() {
    let data = data_of("ci");
    let html = written("ci");
    let commands = |lines: &[String]| lines.iter().filter(|l| l.starts_with("$ ")).count();
    // the session is the right column of the band, one panel for each command
    let hero = hero_of(&html);
    assert_eq!(hero.matches("<div class=\"code-panel\"").count(), commands(&data.hero_terminal), "{hero}");
    assert!(!hero.contains("HERO_PICTURE"), "the band has the terminal, no product picture");
    let features: usize = data.features.iter().map(|f| commands(&f.terminal)).sum();
    assert_eq!(html.matches("<div class=\"code-panel\"").count(), commands(&data.hero_terminal) + features);
    let with_session = data.features.iter().filter(|f| !f.terminal.is_empty()).count();
    assert_eq!(html.matches("<div class=\"term-stack\">").count(), 1 + with_session);
}

#[test]
fn a_session_must_start_with_a_command_and_stay_short_and_a_block_has_one_right_column() {
    let map = map();
    let mut page = data_of("ci");
    let mut f = feature("Session", "A session.");
    f.terminal = vec!["output first".to_string()];
    page.features = vec![f.clone()];
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("starts with a command")));
    f.terminal = (0..=TERMINAL_LINES_MAX).map(|i| format!("$ azci ls {i}")).collect();
    page.features = vec![f.clone()];
    assert!(validate(&[page.clone()], &map).iter().any(|p| p.contains("lines of")));
    f.terminal = vec!["$ azci ls".to_string()];
    f.code = Some("<pre>x</pre>".to_string());
    page.features = vec![f];
    assert!(validate(&[page], &map).iter().any(|p| p.contains("one of code, terminal and screen")));
}

// ---- the picture on the page of ShareDot Pages ------------------------------------------------

// ---- the headline of a page --------------------------------------------------------------------

#[test]
fn the_headlines_of_the_four_product_pages_are_valid_and_in_a_file_of_their_own() {
    let problems = parse_headlines(HEADLINES).err().unwrap_or_default();
    assert!(problems.is_empty(), "doc/page_headlines.toml: {problems:#?}");
    let all = headlines();
    let by: Vec<(&str, &str)> = all.iter().map(|h| (h.product.as_str(), h.text.as_str())).collect();
    assert_eq!(
        by,
        [
            ("ci", "Run your own CI, on your own devices"),
            ("pages", "Discover the true meaning of serverless"),
            ("storage", "Run your own datacenter. Or rent ours."),
            ("sdk", "Cheap storage, in this economy?"),
        ]
    );
    assert_eq!(headline_of("sdk").as_deref(), Some("Cheap storage, in this economy?"));
    assert_eq!(headline_of("workspace"), None, "a product without a line shows its name");
    // The texts of the pages do not carry them, so a new version of those files keeps them.
    assert!(!EMBEDDED.contains("Run your own CI") && !EMBEDDED.contains("true meaning of serverless"));
}

#[test]
fn a_headline_is_one_line_of_one_to_eight_words_and_a_full_stop_or_a_question_mark_is_fine() {
    for ok in [
        "Run your own datacenter. Or rent ours.",
        "Cheap storage, in this economy?",
        "one two three four five six seven eight",
        "Run!",
    ] {
        assert_eq!(headline_problem(ok), None, "{ok}");
    }
    for bad in ["", "   ", "one two three four five six seven eight nine", "two\nlines"] {
        assert!(headline_problem(bad).is_some(), "`{bad}`");
    }
}

#[test]
fn the_headlines_are_checked_against_the_site_map_and_for_their_keys() {
    let broken = |text: &str| parse_headlines(text).err().unwrap_or_default();
    assert!(broken("[[headline]]\nproduct = \"nope\"\ntext = \"A line\"\n").iter().any(|p| p.contains("site map does not have")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"A\"\n[[headline]]\nproduct = \"ci\"\ntext = \"B\"\n")
        .iter()
        .any(|p| p.contains("listed twice")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"\"\n").iter().any(|p| p.contains("one to 8 words")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"a b c d e f g h i\"\n").iter().any(|p| p.contains("one to 8 words")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"A\"\nextra = 1\n").iter().any(|p| p.contains("not readable")));
    assert!(broken("[[headline]]\nproduct = \"ci\"\ntext = \"Fine\"\n").is_empty());
}

// ---- the top of a page: one order for every product of the suite --------------------------------

// ---- /ci: parallel steps at the top, the secrets, the agents --------------------------------------

// ---- /pages: the words from the user's side and the picture of the hero --------------------------

/// The width the picture of /pages has in a column of this width, by the rule of flora.css: `max(80%, min(100%, 364px))`.
fn picture_width(column: f64) -> f64 {
    (0.8 * column).max(column.min(PHONE_COLUMN))
}

/// The column of the band on the phone preset of 412 px: the screen minus 2 x 24 px of padding of `.container`.
const PHONE_COLUMN: f64 = 364.0;

// ---- the install script: the one address of the store a page may show ---------------------------------------------------

/// The one-liner that installs azci and the one that installs azproxy: each program has its own host, the same address answers
/// bash and PowerShell.
const AZCI_ONE_LINER: &str = "curl -fsSL ci.azlin.io/install.sh | bash";
const AZCI_POWERSHELL: &str = "irm ci.azlin.io/install.sh | iex";
const AZPROXY_ONE_LINER: &str = "curl -fsSL proxy.azlin.io/install.sh | bash";
const AZPROXY_POWERSHELL: &str = "irm proxy.azlin.io/install.sh | iex";

/// The read-first form: download the script, look at it, run it.
const AZCI_READ_FIRST: [&str; 3] = ["curl -fsSLo install.sh ci.azlin.io/install.sh", "less install.sh", "bash install.sh"];
const AZPROXY_READ_FIRST: [&str; 3] = ["curl -fsSLo install.sh proxy.azlin.io/install.sh", "less install.sh", "bash install.sh"];

/// Every command line of the install that a page of WASM CI or Page Proxy shows, besides the program names the docs and pages already name.
const INSTALL_LINES: [&str; 10] = [
    AZCI_ONE_LINER,
    AZCI_POWERSHELL,
    AZPROXY_ONE_LINER,
    AZPROXY_POWERSHELL,
    AZCI_READ_FIRST[0],
    AZCI_READ_FIRST[1],
    AZCI_READ_FIRST[2],
    AZPROXY_READ_FIRST[0],
    AZPROXY_READ_FIRST[1],
    AZPROXY_READ_FIRST[2],
];

/// Every page that the generators of these tests write: the product pages, the pages of the tools and the two docs pages, by path.
fn every_page_written_by_the_generators() -> Vec<(String, String)> {
    let map = map();
    let mut all = pages(&map);
    all.extend(crate::docgen::tool_pages::pages(&map).expect("the pages of the tools"));
    all.extend(crate::docgen::tool_docs::pages(&map).expect("the docs pages"));
    all
}

#[test]
fn the_only_address_of_the_store_is_the_install_script_of_azci_and_azproxy() {
    // the command lines that name a host of the store, and the pages that may show each
    let on_azci = ["ci", "ci/ctl", "ci/docs"];
    let on_azproxy = ["pages/proxy", "pages/proxy/docs"];
    let lines: [(&str, Vec<&str>); 6] = [
        (AZPROXY_ONE_LINER, on_azproxy.to_vec()),
        (AZPROXY_POWERSHELL, on_azproxy.to_vec()),
        (AZPROXY_READ_FIRST[0], on_azproxy.to_vec()),
        (AZCI_ONE_LINER, on_azci.to_vec()),
        (AZCI_POWERSHELL, on_azci.to_vec()),
        (AZCI_READ_FIRST[0], on_azci.to_vec()),
    ];
    assert!(AZCI_ONE_LINER.ends_with("ci.azlin.io/install.sh | bash") && AZCI_READ_FIRST[0].ends_with("ci.azlin.io/install.sh"), "nothing after /install.sh");
    assert!(AZPROXY_ONE_LINER.ends_with("proxy.azlin.io/install.sh | bash") && AZPROXY_READ_FIRST[0].ends_with("proxy.azlin.io/install.sh"));
    let all = every_page_written_by_the_generators();
    for (path, html) in &all {
        let mut rest = html.clone();
        for (line, allowed) in &lines {
            let line = esc(line);
            if rest.contains(&line) {
                assert!(allowed.contains(&path.as_str()), "{path}: shows `{line}`, which belongs to {allowed:?}");
            }
            rest = rest.replace(&line, "");
        }
        assert!(
            !rest.contains("ci.azlin.io") && !rest.contains("proxy.azlin.io"),
            "{path}: the address of the store is in more than the install lines"
        );
    }
    // the pages have the lines they show (/ci has the one-liner in its band only): the one-liner of the program first, then the read-first form
    for (path, one_liner, powershell, read_first) in [
        ("ci/ctl", AZCI_ONE_LINER, AZCI_POWERSHELL, AZCI_READ_FIRST),
        ("ci/docs", AZCI_ONE_LINER, AZCI_POWERSHELL, AZCI_READ_FIRST),
        ("pages/proxy", AZPROXY_ONE_LINER, AZPROXY_POWERSHELL, AZPROXY_READ_FIRST),
        ("pages/proxy/docs", AZPROXY_ONE_LINER, AZPROXY_POWERSHELL, AZPROXY_READ_FIRST),
    ] {
        let html = &all.iter().find(|(p, _)| p == path).unwrap_or_else(|| panic!("{path}")).1;
        let at = |text: &str| html.find(&esc(text)).unwrap_or_else(|| panic!("{path}: `{text}` is not on the page"));
        assert!(at(one_liner) < at(read_first[0]), "{path}: the one-liner comes before the read-first form");
        assert!(at(powershell) < at(read_first[0]), "{path}: the PowerShell line comes before the read-first form");
        assert!(at(read_first[0]) < at(read_first[1]) && at(read_first[1]) < at(read_first[2]), "{path}: download, read, run");
    }
    // no page asks the one script for a program by name: each program has its own host
    for (path, html) in &all {
        assert!(!html.contains("-s azproxy") && !html.contains("install.sh azproxy"), "{path}");
    }
    // the first command of the pages of WASM CI and of the page of Page Proxy is the one-liner
    for (path, one_liner) in [("ci", AZCI_ONE_LINER), ("ci/ctl", AZCI_ONE_LINER), ("pages/proxy", AZPROXY_ONE_LINER)] {
        let html = &all.iter().find(|(p, _)| p == path).unwrap().1;
        let main = &html[html.find("<main").unwrap()..];
        let first = main.find("<span class=\"command\">").expect("a command");
        let command = &main[first + "<span class=\"command\">".len()..];
        assert_eq!(&command[..command.find("</span>").unwrap()], esc(one_liner), "{path}: the first command on the page");
    }
}

// ---- /ci: the flows, and no line about the outputs ------------------------------------------------------------------

/// The boxes of /ci in the order of the flows a person goes through, each with the start of the command that its session shows. The
/// other commands (checking a file, plans, the cache, the watcher, the workflow of one job, export, trace, bench) are in the
/// documentation only.
const CI_SECTIONS: [(&str, &str); 5] = [
    ("Run a command", "azci run -- "),
    ("Many steps at once", "azci split "),
    ("Your CI files", "azci run ci:push"),
    ("Your own machines", "azci node add "),
    ("Coding agents", "azci run -- "),
];

/// The verbs of `azci`: the commands of its help text, then the projected commands that an example shows.
const AZCI_VERBS: &[&str] = &[
    "run", "status", "wait", "logs", "cancel", "files", "get", "split", "job", "inventory", "check", "plan", "export", "cache", "tool", "node",
    "report", "metrics", "workaround", "explain", "native", "secret", "bench", "trace", "install", "uninstall", "watch", "network", "join",
    "leave", "mcp", "skill", "artifacts",
];

/// The text a reader sees in the body of a page: what stands between `<main` and `</main>`, without scripts, styles and tags.
fn visible_text(html: &str) -> String {
    let start = html.find("<main").expect("the main element");
    let mut body = html[start..html.find("</main>").expect("the end of main")].to_string();
    for (open, close) in [("<script", "</script>"), ("<style", "</style>")] {
        while let Some(from) = body.find(open) {
            let to = body[from..].find(close).map(|n| from + n + close.len()).unwrap_or(body.len());
            body.replace_range(from..to, " ");
        }
    }
    let mut out = String::new();
    let mut in_tag = false;
    for c in body.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out
}

/// The four pages of WASM CI and ShareDot Pages that this part of the tests reads: (path, html).
fn the_four_pages() -> Vec<(String, String)> {
    let map = map();
    let mut all: Vec<(String, String)> = pages(&map).into_iter().filter(|(p, _)| p == "ci" || p == "pages").collect();
    all.extend(
        crate::docgen::tool_pages::pages(&map)
            .expect("the pages of the tools")
            .into_iter()
            .filter(|(p, _)| p == "ci/ctl" || p == "pages/proxy"),
    );
    assert_eq!(all.len(), 4, "/ci, /ci/ctl, /pages and /pages/proxy");
    all
}


#[test]
fn wasm_ci_has_the_flows_in_order_each_with_its_command_then_the_drive_block() {
    let data = data_of("ci");
    let names: Vec<&str> = data.features.iter().map(|f| f.name.as_str()).collect();
    let mut want: Vec<&str> = CI_SECTIONS.iter().map(|(name, _)| *name).collect();
    want.push("Integrated with AzDrive");
    assert_eq!(names, want, "the flows in this order, then the block of AzDrive");
    // the first command of the page is the one-liner, in the band: the page has no block for the installation
    assert_eq!(data.hero_terminal[0], format!("$ {AZCI_ONE_LINER}"), "the first command of the page installs azci");
    let html = written("ci");
    let mut at = 0;
    for (name, command) in CI_SECTIONS {
        let feature = data.features.iter().find(|f| f.name == name).expect(name);
        assert!(
            feature.terminal.iter().any(|l| l.strip_prefix("$ ").is_some_and(|c| c.starts_with(command))),
            "{name}: its session shows `{command}`"
        );
        let heading = format!("<h2 class=\"feature-title\">{}</h2>", esc(name));
        at += html[at..].find(&heading).unwrap_or_else(|| panic!("{name} is not on the page, or not in its place"));
        assert!(html[at..].contains(&format!("data-copy=\"{}", esc(command))), "{name}: the command `{command}` has its Copy button below the heading");
    }
}

/// The pages of the products that are written as flow text.
const FLOW_TEXT_PAGES: [&str; 2] = ["ci", "pages"];

/// The lines a program prints for a person (a hint, a next step) and the details of a command line that a flow text leaves to the
/// documentation. A transcript on a product page shows what a person types and the result line.
const HINT_LINES: [&str; 5] = ["follow it with", "Next:", "next step", "AzCI:", "try:"];

#[test]
fn the_product_pages_are_flow_text_with_no_list_flag_hint_line_or_detail_of_a_command() {
    // the pages that are rewritten as flow text; the others follow
    for page in embedded().into_iter().filter(|p| FLOW_TEXT_PAGES.contains(&p.product.as_str())) {
        let mut lines: Vec<&str> = page.hero_terminal.iter().map(String::as_str).collect();
        for f in &page.features {
            lines.extend(f.terminal.iter().map(String::as_str));
            assert!(f.items.is_empty() && f.flag.is_none() && f.definitions.is_empty(), "{}: `{}` is flow text, no list and no flag", page.product, f.name);
            let sentences: Vec<&str> = f.text.split(". ").collect();
            assert!(sentences.len() <= FEATURE_SENTENCES_MAX, "{}: `{}` has more than {FEATURE_SENTENCES_MAX} sentences", page.product, f.name);
            for sentence in sentences {
                assert!(sentence.split_whitespace().count() <= 25, "{}: `{sentence}` is a long sentence", page.product);
            }
            for detail in ["--", "exit code", "$HOME", "sha384", "sha256", "GITHUB_", "sudo", "stdin", "stdout", "TLS", "PATH"] {
                assert!(!f.text.contains(detail), "{}: `{}` says `{detail}`, which is for the documentation", page.product, f.name);
            }
        }
        for line in lines {
            for hint in HINT_LINES {
                assert!(!line.contains(hint), "{}: the transcript line `{line}` is a hint of the program", page.product);
            }
        }
    }
    // /ci in particular: at most six blocks
    assert!(data_of("ci").features.len() <= 6);
}

#[test]
fn the_sessions_of_the_built_commands_are_the_real_outputs_and_no_session_shows_a_flag_the_program_does_not_have() {
    let data = data_of("ci");
    let mut lines: Vec<&str> = data.hero_terminal.iter().map(|l| l.as_str()).collect();
    for f in &data.features {
        lines.extend(f.terminal.iter().map(|l| l.as_str()));
    }
    // the first run of a fresh store prints what it does to get its tools, which is not for the page: a later run prints the number only
    assert!(!lines.iter().any(|l| l.starts_with("tools:") || l.starts_with("downloading ")), "the first-run noise");
    // `run` has no --json and `wait` has no --timeout
    assert!(!lines.iter().any(|l| l.contains("--json") || l.contains("--timeout")), "flags the program has not");
    // the real format of a finished job and of a started one
    assert!(
        lines.iter().any(|l| l.strip_prefix("job ").is_some_and(|r| r.contains(": passed, ") && r.ends_with(" s"))),
        "the line of `wait`: job CODE: passed, N s"
    );
    assert!(lines.contains(&"hello"), "the output of `log`");
    // the page shows only commands that azci has, and no session prints a secret
    for gone in ["azci workflow", "azci mesh", "azci install git-hook", "azci enable", "azci repos", "azci setup", "leaked:"] {
        assert!(!lines.iter().any(|l| l.contains(gone)), "{gone}");
    }
}

#[test]
fn the_commands_on_ci_are_commands_of_the_program_and_none_has_an_os_flag() {
    let data = data_of("ci");
    let mut lines: Vec<&str> = data.hero_terminal.iter().map(|l| l.as_str()).collect();
    for f in &data.features {
        lines.extend(f.terminal.iter().map(|l| l.as_str()));
    }
    let mut azci = 0;
    for line in lines.iter().filter_map(|l| l.strip_prefix("$ ")) {
        if let Some(rest) = line.strip_prefix("azci ") {
            azci += 1;
            let verb = rest.split_whitespace().next().expect("a verb");
            assert!(AZCI_VERBS.contains(&verb), "`azci {rest}`: the program has no command `{verb}`");
            assert!(!line.contains("--os "), "`{line}`: the program has no --os flag");
        } else {
            assert!(
                ["echo ", "cat ", "git "].iter().any(|p| line.starts_with(p)) || INSTALL_LINES.contains(&line),
                "`{line}` is no command of the program, and no shell line next to one"
            );
        }
    }
    assert!(azci > 10, "{azci} commands of the program are shown");
    assert!(!written("ci").contains("--os linux"), "the example of the old page is gone");
}

#[test]
fn the_four_pages_say_nothing_that_the_azci_session_forbids() {
    // section 4 of the input: no speed claim, no story of the patches, no system that is not built, no name of a bridge. The address of
    // the store is allowed in the install lines only: see `the_only_address_of_the_store_is_the_install_script_of_azci_and_azproxy`
    const FORBIDDEN: &[&str] = &[
        "azlin-ci-latest", "page-proxy-latest", "faster than", "slower", "windows", "bridge", "gitlab", "upstream",
        "patches", "why we patched", "patch story", "optimises files", "optimizes files", "zstd", "minif", "sealed statement", "row-level",
        "postgres", "socket", "video meeting", "open a connection", "no open port", "join code", "lock-out",
    ];
    for (path, html) in the_four_pages() {
        let text = visible_text(&html).to_lowercase();
        for word in FORBIDDEN {
            assert!(!text.contains(word), "{path}: the page says `{word}`");
        }
    }
    // the tag of a release is in the links of the boxes, which the deploy greys out until the release has its files, and nowhere else
    let all = crate::docgen::tool_pages::pages(&map()).unwrap();
    for (path, tag) in [("ci/ctl", "azlin-ci-latest"), ("pages/proxy", "page-proxy-latest")] {
        let html = &all.iter().find(|(p, _)| p == path).unwrap().1;
        let links = html.matches(&format!("href=\"https://github.com/fschutt/azul/releases/download/{tag}/")).count();
        assert!(links > 0, "{path}");
        assert_eq!(html.matches(tag).count(), links, "{path}: the tag `{tag}` stands in no text, only in the links of the boxes");
    }
}

#[test]
fn the_pages_of_ci_show_no_private_name_and_the_nodes_are_called_what_they_are() {
    for (path, html) in the_four_pages() {
        let text = visible_text(&html);
        for private in ["srv1", "srv2", "mac-mini", "gh-ubuntu", "anna-laptop", "pixel8", "10.", "EUR", "$ 0", "m4p", "/Users/"] {
            assert!(!text.contains(private), "{path}: {private}");
        }
    }
    let ci = visible_text(&written("ci"));
    assert!(ci.contains("example-node"), "the example node is called example-node");
}

// ---- /pages: four sections for the owner of a small shop ---------------------------------------------------------

/// The sections of /pages in order, each with a phrase that its words must hold. Each says what the person wants, what they do and
/// what they see. The details (file endings, folders, servers, the sign-in modes) are in the documentation.
const PAGES_SECTIONS: [(&str, &str); 4] = [
    ("Start your site", "New folder from template"),
    ("Put it online", "Package as page"),
    ("Change it later", "Package the folder again"),
    ("Choose who sees it", "passkey"),
];

fn all_words_of(f: &Feature) -> String {
    let mut out = format!("{}\n{}\n", f.name, f.text);
    for line in f.items.iter().chain(&f.screen).chain(&f.terminal) {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The words of a text in lower case.
fn lower_words(text: &str) -> Vec<String> {
    text.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '.'))
        .map(|w| w.trim_matches('.').to_lowercase())
        .filter(|w| !w.is_empty())
        .collect()
}

#[test]
fn each_section_of_pages_is_one_to_three_plain_sentences_with_no_list() {
    let data = data_of("pages");
    for f in &data.features {
        assert!(f.items.is_empty() && f.flag.is_none() && f.definitions.is_empty(), "{}: flow text, no list", f.name);
        let sentences: Vec<&str> = f.text.split(". ").collect();
        assert!((1..=3).contains(&sentences.len()), "{}: {} sentences", f.name, sentences.len());
        for sentence in sentences {
            assert!(sentence.split_whitespace().count() <= 25, "{}: `{sentence}` is a long sentence", f.name);
        }
    }
}

#[test]
fn the_sign_in_choices_of_pages_are_in_the_text_and_the_five_modes_are_in_the_documentation_in_order() {
    let data = data_of("pages");
    let choose = data.features.iter().find(|f| f.name == "Choose who sees it").expect("the section");
    for choice in ["anyone", "passkey", "account you already run", "your team"] {
        assert!(choose.text.contains(choice), "the text names the choice `{choice}`: {}", choose.text);
    }
    let docs = crate::docgen::tool_docs::proxy_markdown();
    let at = docs.find("## Who may visit").expect("the section of the sign-in modes");
    let part = &docs[at..];
    let part = &part[..part[3..].find("\n## ").map_or(part.len(), |n| n + 3)];
    let mut from = 0;
    for mode in ["Anonymous.", "An identity provider", "Passkeys at the site.", "Team members only.", "Key as account."] {
        from += part[from..].find(mode).unwrap_or_else(|| panic!("`{mode}` is not in the documentation, or not in order")) + mode.len();
    }
    assert!(part.contains("never handles a token"), "{part}");
}

// ---- a printed screen and a list of definitions ---------------------------------------------------

#[test]
fn a_screen_and_a_list_of_definitions_are_checked_like_the_other_parts_of_a_block() {
    let mut f = feature("A", "One sentence.");
    f.screen = vec!["Screen".to_string(), "  row".to_string()];
    assert_eq!(feature_problems("p", &f), Vec::<String>::new());
    let has = |f: &Feature, what: &str| feature_problems("p", f).iter().any(|p| p.contains(what));
    let mut long = f.clone();
    long.screen = (0..=TERMINAL_LINES_MAX).map(|i| format!("row {i}")).collect();
    assert!(has(&long, "the screen of `A`"), "too many lines");
    let mut wide = f.clone();
    wide.screen = vec!["x".repeat(TERMINAL_CHARS_MAX + 1)];
    assert!(has(&wide, "the screen of `A`"), "a line that is too long");
    let mut command = f.clone();
    command.screen = vec!["$ azci ls".to_string()];
    assert!(has(&command, "shows no command"), "a command is a terminal");
    let mut two = f.clone();
    two.terminal = vec!["$ azci ls".to_string()];
    assert!(has(&two, "one of code, terminal and screen"));
    let mut defs = feature("A", "One sentence.");
    defs.definitions = vec![Definition { term: "azci run".to_string(), text: "Start a job.".to_string() }];
    assert_eq!(feature_problems("p", &defs), Vec::<String>::new());
    defs.definitions[0].text = "word ".repeat(DEFINITION_WORDS_MAX + 1);
    assert!(has(&defs, "a definition of `A`"), "too many words");
    defs.definitions[0] = Definition { term: "x".repeat(DEFINITION_TERM_CHARS_MAX + 1), text: "Start a job.".to_string() };
    assert!(has(&defs, "a definition of `A`"), "a term that is too long");
    defs.definitions[0] = Definition { term: " ".to_string(), text: "Start a job.".to_string() };
    assert!(has(&defs, "a definition of `A`"), "an empty term");
    defs.definitions = (0..=DEFINITIONS_MAX).map(|i| Definition { term: format!("azci {i}"), text: "x".to_string() }).collect();
    assert!(has(&defs, "at most"), "too many entries");
}

#[test]
fn the_english_file_of_the_pages_has_every_word_of_the_data() {
    let entries = mirror_entries();
    assert!(entries.len() > 80, "{} entries", entries.len());
    let mut seen = std::collections::BTreeSet::new();
    for (key, english) in &entries {
        assert!(seen.insert(key.clone()), "{key} is given twice");
        let message = crate::l10n::catalog::lookup_english(key)
            .unwrap_or_else(|| panic!("{key} is not in doc/l10n/en/products.ftl: run `azul-doc l10n sync-mirrors`"));
        assert_eq!(crate::l10n::message::plain_text(&message.parts), *english, "{key}: run `azul-doc l10n sync-mirrors`");
    }
}

#[test]
fn a_block_of_the_data_gets_the_keys_of_its_place_in_the_page() {
    let data = embedded().into_iter().find(|d| d.product == "pages").unwrap();
    let blocks = features_for_build("pages", &data.features, None);
    assert_eq!(blocks[0].key.as_deref(), Some("pp-pages-f1"));
    assert_eq!(blocks[3].key.as_deref(), Some("pp-pages-f4"));
    assert_eq!(feature_key("ci", 11), "pp-ci-f12");
    assert_eq!(page_key("ci", "btn-2"), "pp-ci-btn-2");
}
