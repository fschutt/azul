use super::*;
use crate::api::{ApiData, SectionLink};

static API_JSON: &str = include_str!("../../../api.json");

fn lines(text: &[&str]) -> Vec<String> {
    text.iter().map(|s| (*s).to_string()).collect()
}

/// `n` words in short sentences.
fn filler(n: usize) -> Vec<String> {
    vec![vec!["word"; n].join(" ")]
}

fn copy() -> AppCopy {
    AppCopy {
        card: lines(&["A card with one sentence."]),
        web: None,
        description: filler(40),
        sections: ["Text that flows", "Styles", "Pages"]
            .iter()
            .zip(["document", "styles", "pages"])
            .map(|(title, key)| AppSection {
                title: (*title).to_string(),
                text: lines(&["The text flows. It has headings."]),
                shots: vec![SectionShot {
                    scene: key.to_string(),
                    device: Device::Desktop,
                    alt: "A page of text with a heading.".to_string(),
                }],
                cta: None,
            })
            .collect(),
        docs: lines(&["## Getting started", "", "- Start the app."]),
        changelog: vec![ChangelogEntry {
            version: "0.2.0".to_string(),
            date: None,
            notes: lines(&["- The first release."]),
        }],
    }
}

fn manifest() -> Manifest {
    Manifest::embedded()
}

/// Copy for every app of the demo list, so that only the rule under test can fail.
fn everything() -> IndexMap<String, AppCopy> {
    let map = SiteMap::embedded();
    manifest()
        .apps
        .iter()
        .map(|a| {
            let mut c = copy();
            c.web = Some(web_address(&map, &a.package));
            (a.package.clone(), c)
        })
        .collect()
}

fn problems_of(apps: &IndexMap<String, AppCopy>) -> Vec<String> {
    problems_with(apps, &manifest(), &SiteMap::embedded(), &[], &scenes())
}

fn the_real_copy() -> IndexMap<String, AppCopy> {
    let api = ApiData::from_str(API_JSON).expect("api.json parses");
    let latest = api.get_latest_version_str().expect("a version").to_string();
    api.get_version(&latest).expect("the version").apps.clone()
}

#[test]
fn the_copy_in_api_json_has_no_problems() {
    let found = problems(&the_real_copy(), &manifest(), &SiteMap::embedded());
    assert!(found.is_empty(), "api.json, apps:\n  {}", found.join("\n  "));
}

#[test]
fn azdrive_has_the_section_live_preview_in_eight_layouts_and_nothing_names_it_the_old_way() {
    let copy = the_real_copy();
    let titles: Vec<&str> = copy["AzDrive"].sections.iter().map(|s| s.title.as_str()).collect();
    assert!(titles.contains(&"Live Preview in eight layouts"), "{titles:?}");
    assert!(!API_JSON.contains("Eight layouts and live preview"), "the old headline is gone from api.json");
}

/// Every line of the words of an app that a visitor reads: the card, the description, the sections and the docs.
fn words_of(copy: &AppCopy) -> Vec<String> {
    copy.card
        .iter()
        .chain(&copy.description)
        .chain(copy.sections.iter().flat_map(|s| s.text.iter()))
        .chain(&copy.docs)
        .cloned()
        .collect()
}

#[test]
fn the_copy_of_the_presentation_app_calls_it_present_and_never_by_its_package() {
    let copy = the_real_copy();
    let show = &copy["AzShow"];
    for line in words_of(show) {
        assert!(!line.contains("AzShow"), "the package is the technical name, the page says Present: {line}");
    }
    assert!(show.description[0].starts_with("Azlin Present is a native presentation editor"), "{}", show.description[0]);
    assert!(show.docs.iter().any(|l| l.starts_with("Azlin Present opens PowerPoint")), "{:?}", show.docs);
}

#[test]
fn the_copy_of_the_erp_says_sidebar_sign_in_and_database_and_names_no_part_that_is_not_built() {
    let copy = the_real_copy();
    let erp = &copy["AzERP"];
    let docs = erp.docs.join("\n");
    assert!(docs.contains("## Sign-in and database"), "{docs}");
    assert!(docs.contains("sign in with your email address and password"), "{docs}");
    assert!(docs.contains("database on your device"), "{docs}");
    assert!(docs.contains("sidebar lists the pages of the ERP in groups"), "{docs}");
    assert!(docs.contains("Pick a page in the sidebar: Register, Categories"), "the pages are in the sidebar: {docs}");
    assert!(!docs.contains("Switch tabs"), "the pages are no tabs any more: {docs}");
    // the asset register is still what the ERP shows first: the sign-in section is the first of the docs
    assert_eq!(erp.docs[0], "## Sign-in and database");
    // what is not built yet is named nowhere: the sync of the database through AzDrive, mail, the PDF of a document
    for line in words_of(erp) {
        let lower = line.to_lowercase();
        for word in lower.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()) {
            assert!(
                !["sync", "synced", "azdrive", "drive", "mail", "pdf", "invoice", "invoices"].contains(&word),
                "`{word}` names a part that is not built: {line}"
            );
        }
    }
}

#[test]
fn an_app_that_is_pending_has_no_copy_yet() {
    let copy = the_real_copy();
    let manifest = manifest();
    for package in PENDING {
        assert!(manifest.app(package).is_some(), "{package} is no app of the demo list");
        assert!(
            !copy.contains_key(*package),
            "{package} has copy: take it off PENDING in doc/src/docgen/app_copy.rs"
        );
    }
}

#[test]
fn every_app_with_copy_is_an_app_of_the_demo_list() {
    for package in the_real_copy().keys() {
        assert!(manifest().app(package).is_some(), "{package}");
    }
}

#[test]
fn the_front_page_apps_have_a_card() {
    let copy = the_real_copy();
    for front in &SiteMap::embedded().front_apps {
        let card = copy.get(&front.package).map(|c| c.card.clone()).unwrap_or_default();
        assert!(!card.is_empty(), "{} has no card", front.package);
    }
}

/// The address of the web version is data: one field of every app, by the rule
/// `https://<name>.azlin.io` with the name of the app on its page, without the `Az`, in lower case.
#[test]
fn every_app_has_the_web_address_the_rule_gives() {
    let copy = the_real_copy();
    let map = SiteMap::embedded();
    for app in &manifest().apps {
        let web = copy
            .get(&app.package)
            .and_then(|c| c.web.as_deref())
            .unwrap_or_else(|| panic!("{} has no `web` in api.json", app.package));
        assert_eq!(web, web_address(&map, &app.package), "{}", app.package);
        assert!(web.starts_with("https://") && web.ends_with(".azlin.io"), "{web}");
        let name = &web["https://".len()..web.len() - ".azlin.io".len()];
        assert!(
            !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "{web}"
        );
    }
}

#[test]
fn the_web_address_is_the_name_of_the_app_without_the_az_in_lower_case() {
    let map = SiteMap::embedded();
    for (package, name) in [
        ("AzWriter", "docs"),
        ("AzSheets", "sheets"),
        ("AzShow", "present"),
        ("AzNotes", "notes"),
        ("AzContacts", "contacts"),
        ("AzMail", "mail"),
        ("AzMeet", "meet"),
        ("AzCalendar", "calendar"),
        ("AzTasks", "tasks"),
        ("AzDrive", "drive"),
        ("AzERP", "erp"),
        ("AzVideoCut", "videocut"),
    ] {
        assert_eq!(
            web_address(&map, package),
            format!("https://{name}.azlin.io"),
            "{package}"
        );
    }
}

#[test]
fn a_missing_or_wrong_web_address_is_reported() {
    let mut apps = everything();
    apps.get_mut("AzMeet").unwrap().web = None;
    apps.get_mut("AzMail").unwrap().web = Some("https://azmail.azlin.io".to_string());
    let found = problems_of(&apps);
    assert!(
        found.iter().any(|p| p.starts_with("AzMeet web: missing") && p.contains("https://meet.azlin.io")),
        "{found:?}"
    );
    assert!(
        found.iter().any(|p| p.starts_with("AzMail web: https://azmail.azlin.io") && p.contains("https://mail.azlin.io")),
        "{found:?}"
    );
    assert_eq!(found.len(), 2, "{found:?}");
}

#[test]
fn a_complete_copy_has_no_problems() {
    assert_eq!(problems_of(&everything()), Vec::<String>::new());
}

#[test]
fn an_app_without_copy_is_reported_unless_it_is_pending() {
    let mut apps = everything();
    apps.shift_remove("AzSetup");
    apps.shift_remove("AzWriter");
    let found = problems_with(&apps, &manifest(), &SiteMap::embedded(), &["AzSetup"], &scenes());
    assert!(found.iter().any(|p| p.starts_with("AzWriter:")), "{found:?}");
    assert!(!found.iter().any(|p| p.starts_with("AzSetup:")), "{found:?}");
}

#[test]
fn copy_for_an_app_that_is_not_listed_is_reported() {
    let mut apps = everything();
    apps.insert("AzNothing".to_string(), copy());
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.starts_with("AzNothing:")), "{found:?}");
}

#[test]
fn a_front_page_app_needs_a_card() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().card.clear();
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.contains("card has no text")), "{found:?}");
}

#[test]
fn the_rules_for_lines_catch_what_the_wording_guide_forbids() {
    let cases: &[(&str, &str)] = &[
        ("A caf\u{e9} line.", "ASCII"),
        ("- trailing blank ", "trailing"),
        ("| a | b |", "no tables"),
        ("# A title", "own title"),
        ("<b>bold</b> text", "no HTML"),
        ("Pick a colour.", "British"),
        ("See https://example.org for it.", "public page"),
        ("Status: soon", "no status line"),
        ("- Status: planned. Save as Word.", "no status line"),
        ("Write to someone@example.org.", "public page"),
    ];
    for (line, expected) in cases {
        let mut apps = everything();
        apps.get_mut("AzWriter").unwrap().docs = lines(&[line]);
        let found = problems_of(&apps);
        assert!(
            found.iter().any(|p| p.contains(expected)),
            "{line:?} should be reported as `{expected}`: {found:?}"
        );
    }
}

#[test]
fn code_spans_may_hold_angle_brackets() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().docs = lines(&["- Each document is `<id>.md`."]);
    assert_eq!(problems_of(&apps), Vec::<String>::new());
}

#[test]
fn a_planned_item_is_an_error_in_the_description_and_the_docs_and_the_changelog() {
    for part in ["description", "docs", "changelog"] {
        let mut apps = everything();
        let item = lines(&["- Status: planned. Save as Word."]);
        let copy = apps.get_mut("AzWriter").unwrap();
        match part {
            "description" => copy.description.extend(item),
            "docs" => copy.docs.extend(item),
            _ => copy.changelog[0].notes.extend(item),
        }
        let found = problems_of(&apps);
        assert!(
            found.iter().any(|p| p.contains("no status line") && p.contains("nothing about plans")),
            "{part}: {found:?}"
        );
    }
}

#[test]
fn a_run_on_sentence_is_reported() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().docs = filler(60);
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.contains("split it")), "{found:?}");
}

#[test]
fn the_length_of_a_card_and_a_description_is_held() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().card = filler(60);
    apps.get_mut("AzSheets").unwrap().description = filler(10);
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.starts_with("AzWriter card: more than")), "{found:?}");
    assert!(found.iter().any(|p| p.starts_with("AzSheets description: 10 words")), "{found:?}");
}

#[test]
fn a_changelog_needs_an_entry_and_a_date_is_a_day() {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().changelog.clear();
    apps.get_mut("AzSheets").unwrap().changelog[0].date = Some("5 December".to_string());
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.starts_with("AzWriter changelog: needs an entry")), "{found:?}");
    assert!(found.iter().any(|p| p.contains("YYYY-MM-DD")), "{found:?}");
}

#[test]
fn a_description_shows_its_intro_in_the_header_and_the_list_in_the_points_and_shows_no_planned_item() {
    let mut c = copy();
    c.description = lines(&["An intro.", "A second line.", "", "- one", "- two", "- Status: planned. Three.", "- Status: planned. Four."]);
    let html = description_html(Some(&c), "docs");
    assert!(html.starts_with("<div class=\"app-copy app-description\">"), "{html}");
    assert!(html.contains("An intro.") && html.contains("A second line."), "{html}");
    assert!(!html.contains("<li>") && !html.contains("<ul"), "no bullet list in the header: {html}");
    let parts = description_parts(&c.description);
    assert_eq!(parts.intro, lines(&["An intro.", "A second line."]));
    assert_eq!(parts.features, lines(&["one", "two"]));
    let points = points_html(Some(&c), "docs");
    assert_eq!(points.matches("<div class=\"app-point\">").count(), 2, "{points}");
    assert!(!points.contains("<li>") && !points.contains("Three.") && !points.contains("Four.") && !points.contains("lanned"), "{points}");
    assert!(!html.contains("Three.") && !html.contains("lanned"), "{html}");
}
#[test]
fn the_card_and_the_docs_have_their_own_classes() {
    let c = copy();
    assert!(card_html(Some(&c), "docs").contains("app-card-text"));
    assert!(docs_html(Some(&c)).contains("app-docs"));
    assert!(docs_html(Some(&c)).contains("<h2>Getting started</h2>"));
}

#[test]
fn an_app_without_copy_renders_nothing() {
    assert_eq!(card_html(None, "docs"), "");
    assert_eq!(description_html(None, "docs"), "");
    assert_eq!(docs_html(None), "");
    assert_eq!(changelog_html(None, "0.2.0", "2026-12-05"), "");
    let mut empty = copy();
    empty.card.clear();
    assert_eq!(card_html(Some(&empty), "docs"), "");
}

#[test]
fn raw_html_in_the_lines_does_not_reach_the_page() {
    let mut c = copy();
    c.description = lines(&["<script>alert(1)</script>"]);
    assert!(!description_html(Some(&c), "docs").contains("<script>"));
}

#[test]
fn a_release_without_a_date_shows_the_date_of_its_version() {
    let mut c = copy();
    c.changelog.push(ChangelogEntry {
        version: "0.1.0".to_string(),
        date: None,
        notes: lines(&["- Older."]),
    });
    c.changelog.push(ChangelogEntry {
        version: "0.0.9".to_string(),
        date: Some("2026-01-02".to_string()),
        notes: lines(&["- Oldest."]),
    });
    let html = changelog_html(Some(&c), "0.2.0", "2026-12-05");
    assert!(
        html.contains("<h2 class=\"app-release-head\">0.2.0 <time class=\"app-release-date\" datetime=\"2026-12-05\">2026-12-05</time></h2>"),
        "{html}"
    );
    assert!(html.contains("<h2 class=\"app-release-head\">0.1.0</h2>"), "a release with no date has the version alone: {html}");
    assert!(
        html.contains("<h2 class=\"app-release-head\">0.0.9 <time class=\"app-release-date\" datetime=\"2026-01-02\">2026-01-02</time></h2>"),
        "{html}"
    );
    let order: Vec<usize> = ["<h2 class=\"app-release-head\">0.2.0", "<h2 class=\"app-release-head\">0.1.0", "<h2 class=\"app-release-head\">0.0.9"]
        .iter()
        .map(|h| html.find(h).unwrap())
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "the data's order is kept");
}

#[test]
fn a_release_is_one_heading_line_and_its_notes_stand_in_a_box_of_their_own_with_their_lists() {
    let mut c = copy();
    c.changelog[0].notes = lines(&["The first release.", "", "### December 2026", "", "- Added a thing.", "- Added another."]);
    c.changelog.push(ChangelogEntry {
        version: "0.1.0".to_string(),
        date: Some("2026-01-02".to_string()),
        notes: lines(&["- Older."]),
    });
    let html = changelog_html(Some(&c), "0.2.0", "2026-12-05");
    // the version and the date are the one heading, the date has no paragraph of its own
    assert_eq!(html.matches("<h2").count(), 2, "{html}");
    assert!(!html.contains("<p class=\"app-release-date\""), "{html}");
    assert!(
        html.contains("</time></h2>\n<div class=\"app-release-notes\">\n<p>The first release.</p>"),
        "the notes follow the heading line in their box: {html}"
    );
    // the box holds the notes with their month and their list, and it closes before the section does
    let first = &html[..html.find("</section>").unwrap()];
    let notes = &first[first.find("<div class=\"app-release-notes\">").unwrap()..];
    assert!(notes.contains("<h3>December 2026</h3>") && notes.contains("<ul>") && notes.contains("<li>Added a thing.</li>"), "{notes}");
    assert!(notes.ends_with("</div>\n"), "{notes}");
    assert!(!first[..first.find("<div class=\"app-release-notes\">").unwrap()].contains("<li>"), "no note stands before its box");
    // every release has a box of its own
    assert_eq!(html.matches("<div class=\"app-release-notes\">").count(), 2);
    assert_eq!(html.matches("</section>").count(), 2);
}

#[test]
fn a_misspelled_key_is_refused() {
    let json = r#"{"description": [], "docs": [], "changelog": [], "titel": "x"}"#;
    assert!(serde_json::from_str::<AppCopy>(json).is_err());
    let json = r#"{"version": "0.2.0", "notes": [], "dat": "x"}"#;
    assert!(serde_json::from_str::<ChangelogEntry>(json).is_err());
}

#[test]
fn the_copy_keeps_its_place_between_notes_and_api_when_the_file_is_written_again() {
    let json = r#"{
        "0.2.0": {
            "apiversion": 1, "git": "abc", "date": "2026-12-05",
            "notes": ["n"],
            "apps": {"AzWriter": {"card": ["c"], "description": ["d"], "docs": ["x"],
                     "changelog": [{"version": "0.2.0", "notes": ["a"]}]}},
            "api": {}
        }
    }"#;
    let api = ApiData::from_str(json).unwrap();
    let value = serde_json::to_value(&api).unwrap();
    let keys: Vec<&String> = value["0.2.0"].as_object().unwrap().keys().collect();
    let at = |name: &str| keys.iter().position(|k| k.as_str() == name).unwrap();
    assert_eq!(at("apps"), at("notes") + 1, "{keys:?}");
    assert_eq!(at("api"), at("apps") + 1, "{keys:?}");
    let again = ApiData::from_str(&serde_json::to_string(&api).unwrap()).unwrap();
    assert_eq!(again.0["0.2.0"].apps, api.0["0.2.0"].apps);
}

#[test]
fn a_version_without_copy_writes_no_apps_key() {
    let json = r#"{"1.0.0": {"apiversion": 1, "git": "abc", "date": "2026-12-05", "api": {}}}"#;
    let api = ApiData::from_str(json).unwrap();
    let value = serde_json::to_value(&api).unwrap();
    assert!(value["1.0.0"].get("apps").is_none());
}

/// The part of the file between `"apps"` and `"api"`.
fn apps_section(text: &str) -> &str {
    let from = text.find("\n        \"apps\": {").expect("an apps key");
    let to = from + text[from..].find("\n        \"api\": {").expect("the api key");
    &text[from..to]
}

#[test]
fn azul_doc_normalize_writes_the_copy_back_as_it_is() {
    let api = ApiData::from_str(API_JSON).unwrap();
    let written = crate::to_json_pretty_4space(&api).unwrap();
    assert!(
        apps_section(&written) == apps_section(API_JSON),
        "`azul-doc normalize` would change the `apps` of api.json"
    );
}

// ---- the sections ---------------------------------------------------------------------------

/// The alt text of every wanted scene of these tests, and of the pictures that show them.
const ALT: &str = "A page of text with a heading.";

fn wanted_entry(package: &str, device: &str, key: &str) -> String {
    format!(
        "[[scene]]\npackage = \"{package}\"\ndevice = \"{device}\"\nkey = \"{key}\"\n\
         shows = \"The File tab.\"\nsample = \"A short document.\"\nalt = \"{ALT}\"\n"
    )
}

/// Every app has the phone scene `document`, and the desktop scenes `document`, `styles` (the file
/// calls it Home and gives it a key) and `pages`. The pages ask AzWriter for the desktop scene `export`.
fn scenes() -> Scenes {
    let mut screens = String::new();
    for app in &manifest().apps {
        screens.push_str(&format!(
            "[[app]]\npackage = \"{}\"\n\
             [[app.scene]]\nplatform = \"mobile\"\nname = \"Document\"\n\
             [[app.scene]]\nplatform = \"desktop\"\nname = \"Document\"\n\
             [[app.scene]]\nplatform = \"desktop\"\nname = \"Home\"\nkey = \"styles\"\n\
             [[app.scene]]\nplatform = \"desktop\"\nname = \"Pages\"\n",
            app.package
        ));
    }
    Scenes::parse(&screens, &wanted_entry("AzWriter", "desktop", "export")).unwrap()
}

fn shot(scene: &str, device: Device) -> SectionShot {
    SectionShot {
        scene: scene.to_string(),
        device,
        alt: ALT.to_string(),
    }
}

fn section(title: &str) -> AppSection {
    AppSection {
        title: title.to_string(),
        text: lines(&["The text flows. It has headings."]),
        shots: vec![shot("document", Device::Desktop)],
        cta: None,
    }
}

fn with_sections(sections: Vec<AppSection>) -> IndexMap<String, AppCopy> {
    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().sections = sections;
    apps
}

fn section_problems_of(sections: Vec<AppSection>) -> Vec<String> {
    let apps = with_sections(sections);
    problems_with(&apps, &manifest(), &SiteMap::embedded(), &[], &scenes())
}

fn screen(file: &str, platform: &str, key: Option<&str>, width: u32, height: u32) -> Screen {
    Screen {
        platform: platform.to_string(),
        file: file.to_string(),
        width,
        height,
        alt: "the alt of the job".to_string(),
        name: "Document".to_string(),
        key: key.map(str::to_string),
        strip: false,
    }
}

#[test]
fn good_sections_have_no_problems() {
    let mut pair = section("Pages when you need them");
    pair.shots = vec![shot("document", Device::Mobile), shot("document", Device::Desktop)];
    pair.cta = Some(SectionLink {
        label: "Read the docs".to_string(),
        href: "/apps/docs/docs".to_string(),
    });
    let mut keyed = section("Styles");
    keyed.shots = vec![shot("styles", Device::Desktop)];
    let mut wanted = section("Export");
    wanted.shots = vec![shot("export", Device::Desktop)];
    let found = section_problems_of(vec![section("Text that flows"), pair, keyed, wanted]);
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn the_rules_for_sections_catch_what_the_owner_asked_for() {
    let long_text = lines(&[&vec!["word"; 70].join(" ")]);
    let run_on = lines(&[&format!("{}.", vec!["word"; 30].join(" "))]);
    let mut cases: Vec<(AppSection, &str)> = Vec::new();
    let mut s = section("A title that has far too many words in it");
    cases.push((s.clone(), "the title"));
    s = section("Pages.");
    cases.push((s.clone(), "the title"));
    s = section("**Bold** title");
    cases.push((s.clone(), "the title"));
    s = section("Pages");
    s.text = long_text;
    cases.push((s.clone(), "more than 60 words"));
    s = section("Pages");
    s.text = run_on;
    cases.push((s.clone(), "split it"));
    s = section("Pages");
    s.text = lines(&["See https://example.org for it."]);
    cases.push((s.clone(), "public page"));
    s = section("Pages");
    s.text = lines(&["It has a colour."]);
    cases.push((s.clone(), "British"));
    s = section("Pages");
    s.shots = vec![];
    cases.push((s.clone(), "the pictures are one desktop picture"));
    s = section("Pages");
    s.shots = vec![shot("document", Device::Mobile)];
    cases.push((s.clone(), "the pictures are one desktop picture"));
    s = section("Pages");
    s.shots = vec![shot("document", Device::Desktop), shot("document", Device::Mobile)];
    cases.push((s.clone(), "the pictures are one desktop picture"));
    s = section("Pages");
    s.shots = vec![shot("document", Device::Desktop), shot("styles", Device::Desktop)];
    cases.push((s.clone(), "the pictures are one desktop picture"));
    s = section("Pages");
    s.shots = vec![shot("nothing", Device::Desktop)];
    cases.push((s.clone(), "has no desktop scene `nothing`"));
    s = section("Pages");
    s.shots = vec![shot("styles", Device::Mobile)];
    cases.push((s.clone(), "has no mobile scene `styles`"));
    s = section("Pages");
    s.shots = vec![shot("Not A Key", Device::Desktop)];
    cases.push((s.clone(), "is not a key of a scene"));
    s = section("Pages");
    s.shots = vec![shot("document", Device::Mobile), shot("styles", Device::Desktop)];
    cases.push((s.clone(), "have the same key"));
    s = section("Pages");
    s.shots[0].alt = String::new();
    cases.push((s.clone(), "alt text"));
    s = section("Pages");
    s.shots[0].alt = "A *page* of text.".to_string();
    cases.push((s.clone(), "alt text"));
    s = section("Pages");
    s.shots = vec![shot("export", Device::Desktop)];
    s.shots[0].alt = "Another sentence.".to_string();
    cases.push((s.clone(), "differs from the one in scripts/site_scenes_wanted.toml"));
    s = section("Pages");
    s.cta = Some(SectionLink {
        label: "More".to_string(),
        href: "https://example.org/".to_string(),
    });
    cases.push((s.clone(), "starts at the root"));
    for (case, expected) in cases {
        let found = section_problems_of(vec![case.clone()]);
        assert!(
            found.iter().any(|p| p.contains(expected)),
            "{:?} should be reported as `{expected}`: {found:?}",
            case.title
        );
    }
}

#[test]
fn an_app_has_at_most_six_sections_and_no_title_twice() {
    let seven: Vec<AppSection> = (0..7).map(|i| section(&format!("Feature {i}"))).collect();
    let found = section_problems_of(seven);
    assert!(found.iter().any(|p| p.contains("at most 6")), "{found:?}");
    let found = section_problems_of(vec![section("Pages"), section("pages")]);
    assert!(found.iter().any(|p| p.contains("used twice")), "{found:?}");
}

#[test]
fn a_section_in_the_data_is_one_of_the_fields_of_the_schema() {
    let json = r#"{"title": "T", "text": ["x"], "shots": [], "side": "left"}"#;
    assert!(serde_json::from_str::<AppSection>(json).is_err(), "no side field");
    let json = r#"{"scene": "document", "device": "tablet", "alt": "x"}"#;
    assert!(serde_json::from_str::<SectionShot>(json).is_err(), "desktop or mobile");
    let json = r#"{"scene": "document", "device": "desktop", "alt": "x", "file": "a"}"#;
    assert!(serde_json::from_str::<SectionShot>(json).is_err());
}

#[test]
fn the_sections_keep_their_place_between_the_description_and_the_docs() {
    let json = r#"{"0.2.0": {"apiversion": 1, "git": "abc", "date": "2026-12-05", "notes": [],
        "apps": {"AzWriter": {"card": ["c"], "description": ["d"],
            "sections": [{"title": "T", "text": ["x"],
                "shots": [{"scene": "document", "device": "desktop", "alt": "a"}],
                "cta": {"label": "L", "href": "/apps/docs/docs"}}],
            "docs": ["x"], "changelog": []}},
        "api": {}}}"#;
    let api = ApiData::from_str(json).unwrap();
    let value = serde_json::to_value(&api).unwrap();
    let app = value["0.2.0"]["apps"]["AzWriter"].as_object().unwrap();
    let keys: Vec<&str> = app.keys().map(String::as_str).collect();
    assert_eq!(keys, ["card", "description", "sections", "docs", "changelog"]);
    let section = app["sections"][0].as_object().unwrap();
    let keys: Vec<&str> = section.keys().map(String::as_str).collect();
    assert_eq!(keys, ["title", "text", "shots", "cta"]);
    assert_eq!(app["sections"][0]["shots"][0]["device"], "desktop");
}

#[test]
fn an_app_without_sections_writes_no_sections_key() {
    let mut c = copy();
    c.sections.clear();
    let value = serde_json::to_value(c).unwrap();
    assert!(value.get("sections").is_none());
}

#[test]
fn the_scene_lists_of_the_repository_are_valid() {
    let scenes = Scenes::embedded();
    let found = wanted_problems(&scenes, &manifest());
    assert!(found.is_empty(), "scripts/site_scenes_wanted.toml:\n  {}", found.join("\n  "));
    assert!(scenes.has("AzWriter", Device::Desktop, "document"), "the scenes of the job are known");
    assert!(!scenes.has("AzWriter", Device::Desktop, "nothing"));
}

#[test]
fn a_scene_has_the_key_of_its_file_or_its_name_in_lower_case() {
    assert_eq!(key_of_name("Document"), "document");
    assert_eq!(key_of_name("Find and replace"), "find-and-replace");
    assert_eq!(key_of_name(" Page  layout! "), "page-layout");
    let scenes = scenes();
    assert!(scenes.has("AzWriter", Device::Mobile, "document"));
    assert!(scenes.has("AzWriter", Device::Desktop, "document"));
    assert!(scenes.has("AzWriter", Device::Desktop, "styles"), "the key of the file");
    assert!(!scenes.has("AzWriter", Device::Desktop, "home"), "the name has a key of its own");
    assert!(!scenes.has("AzWriter", Device::Mobile, "styles"), "the device counts");
    assert!(scenes.knows("AzWriter", Device::Desktop, "export"), "asked for");
    assert!(!scenes.has("AzWriter", Device::Desktop, "export"), "not made yet");
    assert!(!scenes.knows("AzNothing", Device::Desktop, "document"), "another app");
}

#[test]
fn the_wanted_scenes_are_what_the_job_does_not_have_yet() {
    let screens = "[[app]]\npackage = \"AzWriter\"\n[[app.scene]]\nplatform = \"desktop\"\nname = \"Document\"\n";
    let bad = |wanted: &str| {
        let scenes = Scenes::parse(screens, wanted).unwrap();
        wanted_problems(&scenes, &manifest())
    };
    let entry = wanted_entry;
    assert!(bad(&format!(
        "{}{}",
        entry("AzWriter", "desktop", "export"),
        entry("AzWriter", "mobile", "export")
    ))
    .is_empty());
    assert!(!bad(&entry("AzWriter", "desktop", "document")).is_empty(), "the job has it");
    assert!(
        !bad(&format!(
            "{}{}",
            entry("AzWriter", "desktop", "export"),
            entry("AzWriter", "desktop", "export")
        ))
        .is_empty(),
        "twice"
    );
    assert!(!bad(&entry("AzNothing", "desktop", "export")).is_empty(), "no such app");
    assert!(!bad(&entry("AzMonitor", "mobile", "export")).is_empty(), "AzMonitor has no phone build");
    assert!(!bad(&entry("AzWriter", "desktop", "Two Words")).is_empty(), "the key is one lowercase word");
    let broken = |field: &str, value: &str| {
        let entry = entry("AzWriter", "desktop", "export");
        let line = entry.lines().find(|l| l.starts_with(field)).unwrap().to_string();
        bad(&entry.replace(&line, &format!("{field} = \"{value}\"")))
    };
    assert!(!broken("shows", "").is_empty(), "it must say what to show");
    assert!(!broken("sample", "").is_empty(), "it must say what content it needs");
    assert!(!broken("alt", "").is_empty(), "the alt text is needed");
    assert!(!broken("alt", "A *page*.").is_empty(), "the alt text is plain");
    assert!(Scenes::parse(screens, "[[scene]]\npackage = \"AzWriter\"\nmore = 1\n").is_err(), "no unknown field");
}

#[test]
fn the_blocks_of_a_page_alternate_and_name_their_pictures() {
    let mut pair = section("Pages when you need them");
    pair.shots = vec![shot("document", Device::Mobile), shot("document", Device::Desktop)];
    pair.cta = Some(SectionLink {
        label: "Read the docs".to_string(),
        href: "/apps/docs/docs".to_string(),
    });
    let mut c = copy();
    c.sections = vec![section("Text that flows"), pair, section("Third block")];
    let screens = [
        screen("desktop-1.webp", "desktop", Some("document"), 1280, 800),
        screen("mobile-1.webp", "mobile", None, 412, 843),
    ];
    let html = sections_html(Some(&c), "docs", &screens);
    assert!(html.starts_with("<div class=\"app-features\">"), "{html}");
    assert_eq!(html.matches("<section ").count(), 3);
    let left = html.find("app-feature-text-left").unwrap();
    let right = html.find("app-feature-text-right").unwrap();
    assert!(left < right, "the first block has the text at the left");
    assert_eq!(html.matches("app-feature-text-left").count(), 2, "the third block is like the first");
    assert_eq!(html.matches("app-feature-text-right").count(), 1);
    assert!(html.contains("<h2>Text that flows</h2>"), "{html}");
    assert!(html.contains("aria-label=\"Text that flows\""), "{html}");
    assert!(html.contains("<p>The text flows. It has headings.</p>"), "{html}");
    assert!(
        html.contains("src=\"/apps/docs/desktop-1.webp\" alt=\"A page of text with a heading.\" width=\"1280\" height=\"800\""),
        "{html}"
    );
    assert!(
        html.contains("src=\"/apps/docs/mobile-1.webp\" alt=\"A page of text with a heading.\" width=\"412\" height=\"843\""),
        "the key of a screen is its lower case name when it has none: {html}"
    );
    assert!(html.contains("class=\"app-feature-shots app-feature-shots-pair\""), "{html}");
    let phone = html.find("app-feature-shot-mobile").unwrap();
    let desk = html[phone..].find("app-feature-shot-desktop").unwrap();
    assert!(desk > 0, "the phone picture comes first in a pair");
    assert!(
        html.contains("<a class=\"btn btn-secondary\" href=\"/apps/docs/docs\">Read the docs</a>"),
        "{html}"
    );
    assert_eq!(html.matches("app-feature-cta").count(), 1);
}

#[test]
fn a_scene_the_job_has_not_made_falls_back_to_a_properly_sized_placeholder() {
    let mut c = copy();
    let mut pair = section("Pages");
    pair.shots = vec![shot("later", Device::Mobile), shot("later", Device::Desktop)];
    c.sections = vec![pair];
    let screens = [screen("desktop-1.webp", "desktop", Some("document"), 1280, 800)];
    let html = sections_html(Some(&c), "docs", &screens);
    assert!(html.contains("src=\"/apps/placeholder-mobile.svg\" alt=\"\" width=\"412\" height=\"891\""), "{html}");
    assert!(html.contains("src=\"/apps/placeholder-desktop.svg\" alt=\"\" width=\"1280\" height=\"800\""), "{html}");
    assert!(html.contains("app-feature-shots-pair") && html.contains("<h2>Pages</h2>"), "{html}");
}
#[test]
fn a_screen_of_the_other_device_falls_back_to_the_requested_devices_placeholder() {
    let mut c = copy();
    c.sections = vec![section("Pages")];
    let screens = [screen("mobile-1.webp", "mobile", Some("document"), 412, 843)];
    let html = sections_html(Some(&c), "docs", &screens);
    assert!(html.contains("src=\"/apps/placeholder-desktop.svg\" alt=\"\" width=\"1280\" height=\"800\""), "{html}");
    assert!(!html.contains("mobile-1.webp"), "{html}");
}
#[test]
fn an_app_without_sections_renders_no_blocks() {
    assert_eq!(sections_html(None, "docs", &[]), "");
    let mut c = copy();
    c.sections.clear();
    assert_eq!(sections_html(Some(&c), "docs", &[]), "");
}

#[test]
fn the_text_of_a_section_does_not_carry_html() {
    let mut c = copy();
    let mut s = section("Pages");
    s.title = "<b>Pages</b>".to_string();
    s.text = lines(&["<script>alert(1)</script>"]);
    c.sections = vec![s];
    let html = sections_html(Some(&c), "docs", &[]);
    assert!(!html.contains("<script>"), "{html}");
    assert!(html.contains("&lt;b&gt;Pages&lt;/b&gt;"), "{html}");
}

#[test]
fn the_text_hook_gives_the_heading_and_the_text() {
    let html = section_text_html("docs", 0, &section("Pages"));
    assert_eq!(html, "<h2>Pages</h2>\n<p>The text flows. It has headings.</p>\n");
}

#[test]
fn an_app_of_the_front_page_needs_three_sections() {
    let found = section_problems_of(vec![section("Pages"), section("Styles")]);
    assert!(found.iter().any(|p| p.contains("at least 3 sections")), "{found:?}");
    let mut apps = everything();
    apps.get_mut("AzSetup").unwrap().sections.clear();
    let found = problems_of(&apps);
    assert!(!found.iter().any(|p| p.starts_with("AzSetup")), "an app that is not on the front page needs none: {found:?}");
}

#[test]
fn the_front_page_apps_of_the_repository_have_three_to_six_sections() {
    let copy = the_real_copy();
    for front in &SiteMap::embedded().front_apps {
        let n = copy.get(&front.package).map_or(0, |c| c.sections.len());
        assert!((FRONT_SECTIONS_MIN..=SECTIONS_MAX).contains(&n), "{} has {n} sections", front.package);
    }
}

#[test]
fn shot_markers_are_allowed_in_docs_and_rendered_as_figures() {
    assert_eq!(parse_shot_marker("<!-- shot:desktop:main -->"), Some((Device::Desktop, "main")));
    assert_eq!(parse_shot_marker("  <!-- shot:mobile:inbox -->  "), Some((Device::Mobile, "inbox")));
    assert_eq!(parse_shot_marker("<!-- shot:tablet:main -->"), None);
    assert_eq!(parse_shot_marker("<!-- shot:desktop: -->"), None);
    assert_eq!(parse_shot_marker("<!-- not a shot -->"), None);

    let mut apps = everything();
    apps.get_mut("AzWriter").unwrap().docs = lines(&[
        "## Overview",
        "",
        "<!-- shot:desktop:document -->",
        "<!-- shot:mobile:document -->",
    ]);
    assert_eq!(problems_of(&apps), Vec::<String>::new());

    // Shot markers are still rejected outside docs (e.g. in card).
    apps.get_mut("AzWriter").unwrap().card = lines(&["<!-- shot:desktop:document -->"]);
    let found = problems_of(&apps);
    assert!(found.iter().any(|p| p.contains("no HTML")), "{found:?}");

    let c = copy();
    let html = docs_markdown_html(
        &lines(&["Before.", "<!-- shot:desktop:document -->", "```", "<!-- shot:desktop:document -->", "```"]),
        "docs",
        Some(&c),
        &[],
    );
    assert!(
        html.contains("<figure class=\"pd-figure\"><img src=\"/apps/placeholder-desktop.svg\" alt=\"\" width=\"1280\" height=\"800\" loading=\"lazy\"></figure>"),
        "{html}"
    );
    assert!(html.contains("&lt;!-- shot:desktop:document --&gt;"), "fenced code block stays literal: {html}");
}

// ---- a product page says what exists ----------------------------------------------------------

#[test]
fn no_app_copy_in_api_json_has_a_planned_item_and_the_meeting_apps_promise_no_recording() {
    let apps = the_real_copy();
    for (package, copy) in &apps {
        for (part, text) in [("card", &copy.card), ("description", &copy.description), ("docs", &copy.docs)] {
            for line in text {
                assert!(!line.contains("Status:"), "{package} {part}: {line}");
                assert!(!line.to_lowercase().contains("are planned"), "{package} {part}: {line}");
            }
        }
        assert!(!planned_free_page(copy).contains("Planned."), "{package}");
    }
    // what runs on the device is the transcript and the summary notes: no recording, no emailed summary
    for package in ["AzMeet", "AzChat"] {
        let copy = &apps[package];
        let all: String = copy.description.iter().chain(copy.docs.iter()).cloned().collect::<Vec<_>>().join("\n");
        assert!(!all.contains("Call recording") && !all.contains("emailed"), "{package}: {all}");
    }
    assert!(apps["AzMeet"].docs.iter().any(|l| l.contains("generate summary notes afterward with Write notes.")));
}

/// The part of an app page that holds the points of the description.
fn planned_free_page(copy: &AppCopy) -> String {
    format!("{}{}", description_html(Some(copy), "docs"), points_html(Some(copy), "docs"))
}
