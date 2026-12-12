use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use super::*;
use crate::dllgen::deploy;

const VERSION: &str = "0.2.0";

fn manifest() -> Manifest {
    Manifest::embedded()
}

fn app_of<'a>(m: &'a Manifest, package: &str) -> &'a App {
    m.app(package)
        .unwrap_or_else(|| panic!("{package} is not in scripts/demo_apps.toml"))
}

/// An app made by hand, for the cases the real manifest does not hold.
fn made(package: &str, platforms: &[Platform]) -> App {
    App {
        package: package.to_string(),
        cargo_package: None,
        dir: format!("examples/{}", package.to_lowercase()),
        name: None,
        description: format!("the {package} app"),
        platforms: platforms.to_vec(),
        weight: 1,
        docker: false,
        needs: Vec::new(),
        known_failing: BTreeMap::new(),
        mobile_lib: None,
        qa_only: false,
        status: None,
    }
}

fn with_known_failing(mut app: App, key: &str, why: &str) -> App {
    app.known_failing.insert(key.to_string(), why.to_string());
    app
}

fn manifest_of(apps: Vec<App>) -> Manifest {
    Manifest {
        schema: SCHEMA,
        apps,
    }
}

/// The section of the page, with the routing of the real release page.
fn section(m: &Manifest) -> String {
    demos_section_html(VERSION, m, deploy::asset_url)
}

/// The `<li class='release-os'...>` columns of the section, each as (heading, html of the column).
fn columns_of_section(html: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<li class='release-os") {
        rest = &rest[at..];
        let end = rest.find("</ul></li>").expect("a column is closed") + "</ul></li>".len();
        let column = &rest[..end];
        let head_a = column.find("<strong>").expect("a column has a heading") + "<strong>".len();
        let head_b = column.find("</strong>").expect("a heading is closed");
        out.push((column[head_a..head_b].to_string(), column.to_string()));
        rest = &rest[end..];
    }
    out
}

/// The column of `column` of the page: its html, or None when the page does not write it.
fn column_of(html: &str, column: Column) -> Option<String> {
    let heading = esc(&column.release_heading());
    columns_of_section(html)
        .into_iter()
        .find(|(h, _)| *h == heading)
        .map(|(_, c)| c)
}

/// The names of the links of a column, in the order of the column.
fn link_texts(column_html: &str) -> Vec<String> {
    column_html
        .split("<li><a href='")
        .skip(1)
        .map(|p| {
            let after = p.split("'>").nth(1).expect("a link has a text");
            after.split("</a>").next().unwrap().to_string()
        })
        .collect()
}

/// `python3 scripts/demo_apps.py assets <package>`, as that script prints it: app, column, staged
/// name and release name, tab-separated, a line per built file.
fn assets_lines(m: &Manifest, package: &str) -> String {
    let app = app_of(m, package);
    columns_of(app)
        .into_iter()
        .map(|c| {
            format!(
                "{}\t{}\t{}\t{}\n",
                app.package,
                c.id(),
                staged_name(app, c),
                release_name(app, c)
            )
        })
        .collect()
}

/// What `python3 scripts/demo_apps.py assets AzWidgets` prints. scripts/test_demo_apps.py holds the
/// same lines against the script itself, and a test below holds this file to that one: the names of
/// the built files are spelled in three places (the script, this module, the page) and these lines are
/// where the three are pinned to each other.
const GOLDEN_AZWIDGETS: &str = "\
AzWidgets\tlinux\tAzWidgets-linux\tAzWidgets-linux.tar.gz
AzWidgets\tmacos-arm64\tAzWidgets-macos\tAzWidgets-macos.tar.gz
AzWidgets\tmacos-intel\tAzWidgets-macos-intel\tAzWidgets-macos-intel.tar.gz
AzWidgets\twindows\tAzWidgets-windows.exe\tAzWidgets-windows.exe.tar.gz
AzWidgets\tandroid-arm64\tAzWidgets-android-arm64.apk\tAzWidgets-android-arm64.apk
AzWidgets\tandroid-x86_64\tAzWidgets-android-x86_64.apk\tAzWidgets-android-x86_64.apk
AzWidgets\tios-device\tAzWidgets-ios-device.app.zip\tAzWidgets-ios-device.app.zip
AzWidgets\tios-sim\tAzWidgets-ios-sim.app.zip\tAzWidgets-ios-sim.app.zip
";

/// What `python3 scripts/demo_apps.py assets AzCompanion` prints (desktop and phone, as every app that has both: the owner, 2026-12-08).
const GOLDEN_AZCOMPANION: &str = "\
AzCompanion\tlinux\tAzCompanion-linux\tAzCompanion-linux.tar.gz
AzCompanion\tmacos-arm64\tAzCompanion-macos\tAzCompanion-macos.tar.gz
AzCompanion\tmacos-intel\tAzCompanion-macos-intel\tAzCompanion-macos-intel.tar.gz
AzCompanion\twindows\tAzCompanion-windows.exe\tAzCompanion-windows.exe.tar.gz
AzCompanion\tandroid-arm64\tAzCompanion-android-arm64.apk\tAzCompanion-android-arm64.apk
AzCompanion\tandroid-x86_64\tAzCompanion-android-x86_64.apk\tAzCompanion-android-x86_64.apk
AzCompanion\tios-device\tAzCompanion-ios-device.app.zip\tAzCompanion-ios-device.app.zip
AzCompanion\tios-sim\tAzCompanion-ios-sim.app.zip\tAzCompanion-ios-sim.app.zip
";

// ---------------------------------------------------------------------------------------------
// The manifest
// ---------------------------------------------------------------------------------------------

#[test]
fn the_manifest_that_is_compiled_in_has_no_problems() {
    let m = manifest();
    assert_eq!(m.problems(), Vec::<String>::new());
    assert!(m.apps.len() > 30, "{} apps", m.apps.len());
}

#[test]
fn every_platform_and_column_is_spelled_the_way_the_manifest_and_the_status_file_spell_it() {
    for p in PLATFORMS.iter().copied() {
        assert_eq!(Platform::from_id(p.id()), Some(p));
    }
    for c in COLUMNS.iter().copied() {
        assert_eq!(Column::from_id(c.id()), Some(c));
        // a desktop column is its own platform; a phone column is one of the two files of its platform
        assert_eq!(c.is_desktop(), c.id() == c.platform().id());
    }
    let ids: Vec<&str> = COLUMNS.iter().map(|c| c.id()).collect();
    assert_eq!(
        ids,
        [
            "linux",
            "macos-arm64",
            "macos-intel",
            "windows",
            "android-arm64",
            "android-x86_64",
            "ios-device",
            "ios-sim"
        ]
    );
    let mut sorted = COLUMNS.to_vec();
    sorted.sort();
    assert_eq!(
        sorted,
        COLUMNS.to_vec(),
        "the columns are in the order of their declaration"
    );
    assert_eq!(
        Column::from_id("android"),
        None,
        "a platform is not a column"
    );
    assert_eq!(
        Platform::from_id("ios-sim"),
        None,
        "a column is not a platform"
    );
}

#[test]
fn a_problem_is_named_for_every_way_the_page_could_not_render_an_app() {
    let mut app = made("Azbad", &[]);
    app.description = String::new();
    app.known_failing
        .insert("android".to_string(), "  ".to_string());
    app.known_failing
        .insert("amiga".to_string(), "no".to_string());
    let m = Manifest {
        schema: 2,
        apps: vec![app.clone(), app],
    };
    let problems = m.problems().join("\n");
    for needle in [
        "schema is 2",
        "Azbad is listed twice",
        "breaks the AzXxx convention",
        "the description is empty",
        "builds for no platform",
        "known_failing.android needs the reason",
        "\"amiga\", which is no column or platform",
    ] {
        assert!(
            problems.contains(needle),
            "no problem names {needle:?}:\n{problems}"
        );
    }
    assert_eq!(
        Manifest {
            schema: SCHEMA,
            apps: vec![]
        }
        .problems(),
        ["the manifest names no app"]
    );
    assert!(is_az_name("AzERP") && is_az_name("AzPdf") && is_az_name("AzX9"));
    for bad in [
        "",
        "Az",
        "AzA b",
        "Azul",
        "azMaps",
        "AzMaps-linux",
        "Ax",
        "Az_Maps",
        "AzÄ",
    ] {
        assert!(!is_az_name(bad), "{bad:?}");
    }
}

#[test]
fn an_app_is_shown_by_its_name_and_by_its_package_when_it_has_none() {
    let m = manifest();
    for app in &m.apps {
        assert_eq!(
            app.display_name(),
            app.name.as_deref().unwrap_or(&app.package)
        );
    }
    let mut app = made("AzBare", &[Platform::Linux]);
    assert_eq!(app.display_name(), "AzBare");
    app.name = Some("The Bare App".to_string());
    assert_eq!(app.display_name(), "The Bare App");
    // the files keep the package's name, whatever the page calls the app
    assert_eq!(staged_name(&app, Column::Linux), "AzBare-linux");
    let html = section(&manifest_of(vec![app]));
    assert!(html.contains(">The Bare App</a>"), "{html}");
    assert!(html.contains("AzBare-linux.tar.gz"), "{html}");
}

// ---------------------------------------------------------------------------------------------
// The names of the built files
// ---------------------------------------------------------------------------------------------

#[test]
fn desktop_files_are_named_after_the_package_and_the_platform() {
    let desktop = [
        Column::Linux,
        Column::MacosArm64,
        Column::MacosIntel,
        Column::Windows,
    ];
    let a = made(
        "AzDesk",
        &[
            Platform::Linux,
            Platform::MacosArm64,
            Platform::MacosIntel,
            Platform::Windows,
        ],
    );
    assert_eq!(staged_name(&a, Column::Linux), "AzDesk-linux");
    assert_eq!(staged_name(&a, Column::MacosArm64), "AzDesk-macos");
    assert_eq!(staged_name(&a, Column::MacosIntel), "AzDesk-macos-intel");
    assert_eq!(staged_name(&a, Column::Windows), "AzDesk-windows.exe");
    assert_eq!(release_name(&a, Column::Linux), "AzDesk-linux.tar.gz");
    assert_eq!(
        release_name(&a, Column::Windows),
        "AzDesk-windows.exe.tar.gz"
    );
    for c in desktop {
        assert!(c.is_desktop(), "{}", c.id());
        assert_eq!(
            release_name(&a, c),
            format!("{}.tar.gz", staged_name(&a, c))
        );
        assert_eq!(asset_path(&a, c), format!("demos/{}", staged_name(&a, c)));
    }
}

#[test]
fn the_phone_files_have_the_names_azreview_downloads_and_are_not_tarred() {
    let a = made("AzPhone", &[Platform::Android, Platform::Ios]);
    assert_eq!(
        staged_name(&a, Column::AndroidArm64),
        "AzPhone-android-arm64.apk"
    );
    assert_eq!(
        staged_name(&a, Column::AndroidX86_64),
        "AzPhone-android-x86_64.apk"
    );
    assert_eq!(
        staged_name(&a, Column::IosDevice),
        "AzPhone-ios-device.app.zip"
    );
    assert_eq!(staged_name(&a, Column::IosSim), "AzPhone-ios-sim.app.zip");
    for c in [
        Column::AndroidArm64,
        Column::AndroidX86_64,
        Column::IosDevice,
        Column::IosSim,
    ] {
        assert_eq!(release_name(&a, c), staged_name(&a, c), "{}", c.id());
        assert_eq!(
            asset_path(&a, c),
            format!("mobile-apps/{}", staged_name(&a, c))
        );
        assert!(!c.is_desktop());
    }
}

#[test]
fn the_old_phone_names_are_gone_from_the_page() {
    let m = manifest();
    let html = section(&m);
    for old in [
        "-ios.app.zip",
        "-android.apk",
        "-ios.ipa",
        ".ipa",
        "mobile-apps/",
    ] {
        assert!(!html.contains(old), "the page still has {old:?}");
    }
    for app in &m.apps {
        for c in columns_of(app) {
            for name in [staged_name(app, c), release_name(app, c)] {
                for old in ["-ios.app.zip", "-android.apk", "-ios.ipa"] {
                    assert!(
                        !name.ends_with(old),
                        "{name} is spelled the way the page used to spell it"
                    );
                }
            }
        }
    }
}

#[test]
fn a_phone_app_builds_both_files_of_each_phone_platform() {
    let phone = made("AzPhone", &[Platform::Android, Platform::Ios]);
    assert_eq!(
        columns_of(&phone),
        [
            Column::AndroidArm64,
            Column::AndroidX86_64,
            Column::IosDevice,
            Column::IosSim
        ]
    );
    let droid = made("AzDroid", &[Platform::Android]);
    assert_eq!(
        columns_of(&droid),
        [Column::AndroidArm64, Column::AndroidX86_64]
    );
    let desktop = made(
        "AzDesk",
        &[
            Platform::Linux,
            Platform::MacosArm64,
            Platform::MacosIntel,
            Platform::Windows,
        ],
    );
    assert_eq!(
        columns_of(&desktop),
        [
            Column::Linux,
            Column::MacosArm64,
            Column::MacosIntel,
            Column::Windows
        ]
    );
    assert_eq!(columns_of(&made("AzAll", &PLATFORMS)), COLUMNS.to_vec());
    // and in the real manifest the files of an app are what its platforms say: one for a desktop
    // platform, two for a phone platform
    for app in &manifest().apps {
        let platforms: BTreeSet<Platform> = app.platforms.iter().copied().collect();
        let want: usize = platforms
            .iter()
            .map(|p| match p {
                Platform::Android | Platform::Ios => 2,
                _ => 1,
            })
            .sum();
        assert_eq!(columns_of(app).len(), want, "{}", app.package);
    }
}

#[test]
fn the_columns_of_an_app_come_in_column_order_whatever_the_order_of_its_platforms() {
    let app = made(
        "AzMixed",
        &[
            Platform::Ios,
            Platform::Windows,
            Platform::Android,
            Platform::Linux,
            Platform::Linux,
        ],
    );
    assert_eq!(
        columns_of(&app),
        [
            Column::Linux,
            Column::Windows,
            Column::AndroidArm64,
            Column::AndroidX86_64,
            Column::IosDevice,
            Column::IosSim
        ]
    );
}

#[test]
fn no_two_assets_share_a_name() {
    let m = manifest();
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut lower: BTreeMap<String, String> = BTreeMap::new();
    let mut count = 0;
    for app in &m.apps {
        for c in columns_of(app) {
            let who = format!("{} {}", app.package, c.id());
            for name in BTreeSet::from([staged_name(app, c), release_name(app, c)]) {
                if let Some(other) = seen.insert(name.clone(), who.clone()) {
                    panic!("{name}: {who} and {other}");
                }
                // a Mac or a Windows machine keeps files that differ in case in one place
                if let Some(other) = lower.insert(name.to_lowercase(), who.clone()) {
                    panic!("{name} differs only in case from a name of {other}");
                }
                count += 1;
            }
        }
    }
    println!("{count} asset names, all different");
    assert!(count > 100);
}

#[test]
fn the_names_are_the_ones_scripts_demo_apps_py_prints() {
    let m = manifest();
    assert_eq!(assets_lines(&m, "AzWidgets"), GOLDEN_AZWIDGETS);
    assert_eq!(assets_lines(&m, "AzCompanion"), GOLDEN_AZCOMPANION);
}

#[test]
fn the_two_path_prefixes_are_names_that_route_to_release_assets() {
    // nothing is stored under demos/ or mobile-apps/: they are the names the page links from, and
    // they stay LARGE (a release asset), a desktop demo tarred and a phone file not
    assert!(deploy::is_large("demos/AzX-linux") && deploy::is_tarred("demos/AzX-linux"));
    assert!(
        deploy::is_large("demos/AzX-windows.exe") && deploy::is_tarred("demos/AzX-windows.exe")
    );
    assert!(deploy::is_large("mobile-apps/AzX-android-arm64.apk"));
    assert!(!deploy::is_tarred("mobile-apps/AzX-android-arm64.apk"));
    assert!(deploy::is_large("mobile-apps/AzX-ios-sim.app.zip"));
    assert!(!deploy::is_tarred("mobile-apps/AzX-ios-sim.app.zip"));
    assert_eq!(
        deploy::asset_url("1.2.3", "demos/AzX-linux"),
        "https://github.com/fschutt/azul/releases/download/1.2.3/AzX-linux.tar.gz"
    );
    assert_eq!(
        deploy::asset_url("1.2.3", "mobile-apps/AzX-ios-device.app.zip"),
        "https://github.com/fschutt/azul/releases/download/1.2.3/AzX-ios-device.app.zip"
    );
}

#[test]
fn the_asset_routing_gives_the_release_name_for_every_app_and_column() {
    let m = manifest();
    let mut checked = 0;
    for app in &m.apps {
        for column in columns_of(app) {
            let path = asset_path(app, column);
            assert!(
                path.starts_with(if column.is_desktop() {
                    "demos/"
                } else {
                    "mobile-apps/"
                }),
                "{path}"
            );
            let url = deploy::asset_url(VERSION, &path);
            let want = format!(
                "https://github.com/fschutt/azul/releases/download/{VERSION}/{}",
                release_name(app, column)
            );
            assert_eq!(url, want, "{} {}", app.package, column.id());
            checked += 1;
        }
    }
    println!("{checked} files route to the GitHub release under their release name");
    let built: usize = m.apps.iter().map(|a| columns_of(a).len()).sum();
    assert_eq!(checked, built);
}

#[test]
fn a_blank_reason_names_no_known_failure_and_a_column_is_asked_before_its_platform() {
    let app = with_known_failing(
        made("AzX", &[Platform::Android, Platform::Ios, Platform::Linux]),
        "android",
        "no cdylib",
    );
    assert_eq!(known_failing(&app, Column::AndroidArm64), Some("no cdylib"));
    assert_eq!(
        known_failing(&app, Column::AndroidX86_64),
        Some("no cdylib")
    );
    assert_eq!(known_failing(&app, Column::IosSim), None);
    assert_eq!(known_failing(&app, Column::Linux), None);

    let app = with_known_failing(app, "android-arm64", "the arm64 library is missing");
    assert_eq!(
        known_failing(&app, Column::AndroidArm64),
        Some("the arm64 library is missing")
    );
    assert_eq!(
        known_failing(&app, Column::AndroidX86_64),
        Some("no cdylib")
    );

    let app = with_known_failing(made("AzY", &[Platform::Ios]), "ios", " ");
    assert_eq!(known_failing(&app, Column::IosDevice), None);
    let app = with_known_failing(
        with_known_failing(made("AzZ", &[Platform::Ios]), "ios-sim", ""),
        "ios",
        "signing",
    );
    assert_eq!(
        known_failing(&app, Column::IosSim),
        Some("signing"),
        "a blank column reason falls through to the platform's"
    );
}

// ---------------------------------------------------------------------------------------------
// The Demos section
// ---------------------------------------------------------------------------------------------

#[test]
fn the_section_is_a_list_of_columns_with_a_link_for_each_binary_and_nothing_else() {
    let html = section(&manifest());
    assert!(
        html.starts_with("<ul class='release-demos' id='demo-list'>"),
        "{}",
        &html[..60]
    );
    assert!(html.ends_with("</ul>"));
    // no table, no sentence, no dash, no reason, no picture: a heading and links
    for not_on_the_page in [
        "<table", "<td", "<th", "<tr", "<p>", "<p ", "<h3", "<h4", "<img", "<small", "<div",
        "title=", "aria-label", "demo-none", "demo-cell", "demo-app", "tabindex", "not available",
        "not built", "Needs ", "unsigned", "self-contained", "Dockerfile</a>", "release-builder",
    ] {
        assert!(
            !html.contains(not_on_the_page),
            "the section has {not_on_the_page:?}: {html}"
        );
    }
    let tags: BTreeSet<String> = html
        .split('<')
        .skip(1)
        .map(|t| {
            t.split(|c: char| c == '>' || c.is_whitespace())
                .next()
                .unwrap()
                .trim_start_matches('/')
                .to_string()
        })
        .collect();
    assert_eq!(
        tags,
        ["a", "code", "li", "pre", "strong", "ul"]
            .iter()
            .map(|t| t.to_string())
            .collect::<BTreeSet<_>>()
    );
}

#[test]
fn the_columns_are_the_files_in_the_order_of_the_manifest_and_each_holds_its_apps_in_order() {
    let m = manifest();
    let html = section(&m);
    let page: Vec<String> = columns_of_section(&html)
        .into_iter()
        .map(|(h, _)| h)
        .filter(|h| !h.starts_with("Web "))
        .collect();
    let want: Vec<String> = COLUMNS
        .iter()
        .copied()
        .filter(|c| {
            m.apps
                .iter()
                .any(|a| matches!(cell(a, *c), Cell::Download { .. }))
        })
        .map(|c| esc(&c.release_heading()))
        .collect();
    assert_eq!(page, want);
    assert!(want.len() >= 6, "the page has the columns of the manifest: {want:?}");
    for column in COLUMNS.iter().copied() {
        let apps: Vec<String> = m
            .apps
            .iter()
            .filter(|a| matches!(cell(a, column), Cell::Download { .. }))
            .map(|a| esc(a.display_name()))
            .collect();
        match column_of(&html, column) {
            Some(c) => assert_eq!(link_texts(&c), apps, "{}", column.id()),
            None => assert!(apps.is_empty(), "{} has apps but no column", column.id()),
        }
    }
}

#[test]
fn the_headings_are_the_ones_of_the_old_page_and_the_phone_files_say_what_they_are() {
    for (column, heading) in [
        (Column::Linux, "Linux"),
        (Column::MacosArm64, "macOS (M1+)"),
        (Column::MacosIntel, "macOS (Intel, 10.12+)"),
        (Column::Windows, "Windows"),
        (Column::AndroidArm64, "Android (.apk, sideload)"),
        (Column::AndroidX86_64, "Android emulator (.apk)"),
        (Column::IosDevice, "iOS device (.app)"),
        (Column::IosSim, "iOS Simulator (.app)"),
    ] {
        assert_eq!(column.release_heading(), heading, "{}", column.id());
    }
    // the apps pages keep their own headings
    assert_eq!(Column::AndroidArm64.heading(), "Android arm64 APK");
    assert_eq!(Column::MacosIntel.heading(), "macOS Intel");
    let headings: BTreeSet<String> = COLUMNS.iter().map(|c| c.release_heading()).collect();
    assert_eq!(headings.len(), COLUMNS.len(), "two columns share a heading");
}

#[test]
fn the_headings_come_from_the_data_file_and_are_not_spelled_in_the_generator() {
    let table: toml::Table = toml::from_str(HEADINGS_TOML).expect("the headings parse");
    let columns = table["column"].as_table().expect("a [column] table");
    assert_eq!(columns.len(), COLUMNS.len(), "a heading for every column and no other");
    for c in COLUMNS.iter().copied() {
        assert_eq!(
            columns[c.id()].as_str().expect("a string"),
            c.release_heading()
        );
    }
    assert_eq!(web_heading(), "Web (Docker, experimental)");
    let source = include_str!("demo_apps.rs");
    for spelled in ["macOS (M1+)", "Android (.apk, sideload)", "iOS Simulator (.app)", "Web (Docker"] {
        assert!(
            !source.contains(spelled),
            "demo_apps.rs spells {spelled:?}: the headings are in doc/templates/release-demos.toml"
        );
    }
}

#[test]
fn a_link_exists_for_exactly_the_built_columns_that_are_not_known_failing() {
    let m = manifest();
    let html = section(&m);
    let mut links = 0;
    for app in &m.apps {
        let built = columns_of(app);
        for column in COLUMNS.iter().copied() {
            let failing = known_failing(app, column).is_some();
            let want_link = built.contains(&column) && !failing;
            let url = deploy::asset_url(VERSION, &asset_path(app, column));
            let entry = format!("<li><a href='{url}'>{}</a></li>", esc(app.display_name()));
            assert_eq!(
                html.matches(&entry).count(),
                usize::from(want_link),
                "{} {}: {entry}",
                app.package,
                column.id()
            );
            links += usize::from(want_link);
        }
    }
    let web = m.apps.iter().filter(|a| a.docker).count();
    assert_eq!(html.matches("<a ").count(), links, "one link for each file");
    assert_eq!(
        html.matches("<li>").count(),
        links + web,
        "an entry of a column is a link, an entry of the web column is a command"
    );
    println!("{links} links in {} columns", columns_of_section(&html).len());
}

#[test]
fn an_app_that_is_not_built_for_a_platform_or_known_failing_has_no_entry_and_no_text() {
    let phone = with_known_failing(
        made("AzPhone", &[Platform::Android, Platform::Ios]),
        "ios",
        "no bin yet, <b>see</b> the log",
    );
    let desk = made("AzDesk", &[Platform::Linux, Platform::Windows]);
    let m = manifest_of(vec![desk, phone]);
    let html = section(&m);
    // the iOS build fails: the app is in the Android columns and in no iOS column
    assert_eq!(
        link_texts(&column_of(&html, Column::AndroidArm64).expect("an Android column")),
        ["AzPhone"]
    );
    assert!(column_of(&html, Column::IosDevice).is_none(), "{html}");
    assert!(column_of(&html, Column::IosSim).is_none(), "{html}");
    // a desktop app is in no phone column, a phone app in no desktop column
    assert!(column_of(&html, Column::MacosArm64).is_none(), "{html}");
    assert_eq!(
        link_texts(&column_of(&html, Column::Linux).expect("a Linux column")),
        ["AzDesk"]
    );
    // nothing says why, and nothing marks the hole
    for text in ["no bin yet", "the log", "not available", "-</", "not built"] {
        assert!(!html.contains(text), "{text:?} is in {html}");
    }
    assert_eq!(html.matches("<a ").count(), 4, "{html}");
}

#[test]
fn a_column_nothing_is_built_as_is_not_written() {
    let only_linux = manifest_of(vec![made("AzDesk", &[Platform::Linux])]);
    let html = section(&only_linux);
    assert_eq!(columns_of_section(&html).len(), 1, "{html}");
    let failing = manifest_of(vec![with_known_failing(
        made("AzFail", &[Platform::Linux]),
        "linux",
        "does not link",
    )]);
    assert_eq!(
        section(&failing),
        "<ul class='release-demos' id='demo-list'>\n                \n              </ul>"
    );
}

#[test]
fn the_name_of_an_app_is_escaped_and_is_the_text_of_its_link() {
    let mut app = made("AzText", &[Platform::Linux]);
    app.description = "an <b>app</b> that's \"quoted\" & done".to_string();
    app.needs = vec!["a meeting server (the `meet` worker)".to_string()];
    app.name = Some("Az <Text>".to_string());
    let html = section(&manifest_of(vec![app]));
    assert!(html.contains(">Az &lt;Text&gt;</a>"), "{html}");
    assert!(!html.contains("<Text>"), "{html}");
    // what the manifest says about the app besides its name is not on the page
    for text in ["quoted", "meet", "worker", "<b>"] {
        assert!(!html.contains(text), "{text:?} is in {html}");
    }
}

/// The first fault in the nesting of the tags of generated html (every tag is closed, in order), or
/// None. The section writes no void element and no `>` inside an attribute (the text is escaped).
fn unbalanced_tag(html: &str) -> Option<String> {
    let mut stack: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        let Some(end) = rest.find('>') else {
            return Some("a tag that never ends".to_string());
        };
        let tag = &rest[..end];
        rest = &rest[end + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            match stack.pop() {
                Some(open) if open == name.trim() => {}
                other => return Some(format!("</{name}> closes {other:?}")),
            }
        } else if !tag.ends_with('/') {
            let name = tag
                .split(|c: char| c.is_whitespace())
                .next()
                .unwrap_or_default();
            stack.push(name.to_string());
        }
    }
    if stack.is_empty() {
        None
    } else {
        Some(format!("never closed: {stack:?}"))
    }
}

#[test]
fn the_section_is_well_formed_html_and_its_only_ids_are_the_list_and_the_anchors_of_the_web_rows() {
    let m = manifest();
    let html = section(&m);
    assert_eq!(unbalanced_tag(&html), None);
    let ids: Vec<&str> = html
        .split(" id='")
        .skip(1)
        .map(|p| p.split('\'').next().unwrap())
        .collect();
    // The list, then the anchor of the commands of each web app (the buttons of the pages of the
    // apps link to them), in the order of the manifest. No other id.
    let mut want = vec!["demo-list".to_string()];
    want.extend(m.apps.iter().filter_map(web_anchor));
    assert_eq!(ids, want);
    // a manifest with every awkward text is well formed too
    let mut app = made("AzText", &[Platform::Linux, Platform::Android]);
    app.name = Some("an <b>app</b> & \"more\"".to_string());
    app.known_failing
        .insert("android".to_string(), "<i>no</i> cdylib".to_string());
    app.docker = true;
    assert_eq!(unbalanced_tag(&section(&manifest_of(vec![app]))), None);
    // the checker itself finds what it is for
    assert!(unbalanced_tag("<p><b>x</p>").is_some());
    assert!(unbalanced_tag("<p>x").is_some());
    assert!(unbalanced_tag("x</p>").is_some());
    assert!(unbalanced_tag("<p x='1'>x</p>").is_none());
}

#[test]
fn the_release_page_has_no_text_of_its_own_under_demos() {
    // the AzBuilder block, the sentences and the table were taken off the page: the Demos
    // section is the generator above and the heading, nothing else
    let deploy_source = include_str!("deploy.rs");
    let template = include_str!("../../templates/release-page.template.html");
    for (file, text) in [("deploy.rs", deploy_source), ("release-page.template.html", template)] {
        for junk in [
            "release-builder",
            "AzBuilder",
            "demo-table",
            "release-demo-table",
            "One row per demo app",
            "A dash means",
        ] {
            assert!(!text.contains(junk), "{file} has {junk:?} again");
        }
    }
    let css = include_str!("../../templates/docs-release.css");
    for junk in ["release-builder", "release-demo-table", "demo-na", "demo-reason"] {
        assert!(!css.contains(junk), "docs-release.css has {junk:?} again");
    }
    assert!(
        template.contains("<h2 id='demos'>Demos</h2>\n              $$demos_section$$\n"),
        "the heading is followed by the section and nothing else"
    );
}

// ---------------------------------------------------------------------------------------------
// The web (Docker) column
// ---------------------------------------------------------------------------------------------

/// The web column of a section, or "".
fn web_column(html: &str) -> String {
    columns_of_section(html)
        .into_iter()
        .find(|(h, _)| h.starts_with("Web "))
        .map(|(_, c)| c)
        .unwrap_or_default()
}

#[test]
fn the_web_column_holds_exactly_the_docker_apps_with_the_two_commands_that_run_them() {
    let m = manifest();
    let web = web_column(&section(&m));
    assert!(
        web.starts_with(
            "<li class='release-os release-os-web'><strong>Web (Docker, experimental)</strong>"
        ),
        "{web}"
    );
    let names: Vec<&str> = web
        .split("<li><strong>")
        .skip(1)
        .map(|r| r.split("</strong>").next().unwrap())
        .collect();
    let want: Vec<&str> = m
        .apps
        .iter()
        .filter(|a| a.docker)
        .map(|a| a.display_name())
        .collect();
    assert_eq!(names, want);
    assert!(!want.is_empty(), "the page has a web column");
    for app in m.apps.iter().filter(|a| a.docker) {
        // the command is copied out of the page, so it names the site
        let url = format!("https://azul.rs{}", deploy::asset_url(VERSION, &dockerfile_name(app)));
        assert!(url.starts_with("https://azul.rs/ui/release/0.2.0/"), "{url}");
        let tag = app.package.to_lowercase();
        assert!(
            web.contains(&format!(
                "docker build {url} -t {tag}\ndocker run -p 8080:8080 {tag}</code></pre></li>"
            )),
            "{}",
            app.package
        );
    }
    // an app without a Dockerfile is not in it
    for app in m.apps.iter().filter(|a| !a.docker) {
        assert!(!web.contains(&dockerfile_name(app)), "{}", app.package);
    }
    // the column holds commands: no link, no sentence
    assert!(!web.contains("<a "), "{web}");
    assert!(!web.contains("<p>") && !web.contains("<p "), "{web}");
}

#[test]
fn the_commands_of_a_web_app_have_the_anchor_the_pages_of_the_apps_link_to_and_other_apps_have_none() {
    let m = manifest();
    let html = section(&m);
    for app in &m.apps {
        match web_anchor(app) {
            Some(anchor) => {
                assert!(app.docker, "{}", app.package);
                assert_eq!(anchor, format!("demo-web-{}", app.package));
                assert_eq!(html.matches(&format!("<pre id='{anchor}'>")).count(), 1, "{}", app.package);
            }
            None => {
                assert!(!app.docker, "{}", app.package);
                assert!(!html.contains(&format!("demo-web-{}", app.package)), "{}", app.package);
            }
        }
    }
}

#[test]
fn the_web_column_comes_last_and_is_not_written_without_a_docker_app() {
    let m = manifest();
    let html = section(&m);
    let columns = columns_of_section(&html);
    assert!(columns.last().expect("columns").0.starts_with("Web "));
    assert_eq!(
        columns.iter().filter(|(h, _)| h.starts_with("Web ")).count(),
        1
    );
    let plain = section(&manifest_of(vec![made("AzPlain", &[Platform::Linux])]));
    assert!(!plain.contains("Docker") && !plain.contains("docker"), "{plain}");
    assert_eq!(web_column(&plain), "");
}

#[test]
fn the_dockerfiles_the_deploy_copies_are_the_ones_the_page_names() {
    let m = manifest();
    let copies = dockerfile_copies(&m);
    let want: Vec<(String, String)> = m
        .apps
        .iter()
        .filter(|a| a.docker)
        .map(|a| {
            (
                format!("{}/Dockerfile", a.dir),
                format!("{}.Dockerfile", a.package),
            )
        })
        .collect();
    assert_eq!(copies, want);
    let web = web_column(&section(&m));
    for (_, published) in &copies {
        assert!(
            web.contains(&format!("/{published} ")),
            "the page does not name {published}"
        );
    }
    // the Dockerfile is published under the PACKAGE name (not the directory's: the old copy wrote
    // azul-paint.Dockerfile where the page named AzPaint.Dockerfile)
    let mut docker = made("AzDock", &[Platform::Linux]);
    docker.docker = true;
    docker.dir = "examples/azul-dock/".to_string();
    let plain = made("AzPlain", &[Platform::Linux]);
    assert_eq!(
        dockerfile_copies(&manifest_of(vec![docker, plain])),
        [(
            "examples/azul-dock/Dockerfile".to_string(),
            "AzDock.Dockerfile".to_string()
        )]
    );
}

// ---------------------------------------------------------------------------------------------
// The README of examples.zip
// ---------------------------------------------------------------------------------------------

#[test]
fn the_readme_of_the_examples_calls_the_demos_self_contained_and_separate_downloads() {
    let readme = deploy::examples_readme(VERSION);
    assert!(readme.contains("self-contained"), "{readme}");
    assert!(
        readme.contains("linked statically against the prebuilt libazul.a"),
        "{readme}"
    );
    // the archive holds the example sources and libazul; the demos are separate downloads
    assert!(
        readme.contains("separate downloads on the release page"),
        "{readme}"
    );
    assert!(readme.contains("example sources"), "{readme}");
    let html = section(&manifest());
    for old in [
        "one dll, many small binaries",
        "instead of bundling",
        "every app links the same one library",
        "under `demos/`",
        "added by CI",
    ] {
        assert!(
            !readme.contains(old),
            "the README of examples.zip still says {old:?}"
        );
        assert!(!html.contains(old), "the page still says {old:?}");
    }
    assert!(
        readme.starts_with("# Azul GUI Framework v0.2.0\n"),
        "{readme}"
    );
}

// ---------------------------------------------------------------------------------------------
// Everything below reads the repository (and needs the toml crate)
// ---------------------------------------------------------------------------------------------

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("doc/ has a parent")
        .to_path_buf()
}

fn cargo_toml(path: &Path) -> toml::Table {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    toml::from_str::<toml::Table>(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn package_name(manifest: &toml::Table) -> Option<&str> {
    manifest.get("package")?.get("name")?.as_str()
}

/// The `name` of every `[[bin]]` a Cargo.toml declares.
fn bin_names(manifest: &toml::Table) -> Vec<String> {
    manifest
        .get("bin")
        .and_then(|b| b.as_array())
        .map(|bins| {
            bins.iter()
                .filter_map(|b| b.get("name")?.as_str().map(String::from))
                .collect::<Vec<String>>()
        })
        .unwrap_or_default()
}

/// {package: directory} of the Az packages the workspace lists (the members of the root Cargo.toml).
fn workspace_az_packages() -> BTreeMap<String, String> {
    let root = repo_root();
    let workspace = cargo_toml(&root.join("Cargo.toml"));
    let members: Vec<String> = workspace
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(|m| m.as_array())
        .expect("the root Cargo.toml has [workspace] members")
        .iter()
        .filter_map(|m| m.as_str().map(String::from))
        .collect();
    let mut found = BTreeMap::new();
    for member in members {
        let path = root.join(&member).join("Cargo.toml");
        if !path.is_file() {
            continue;
        }
        let manifest = cargo_toml(&path);
        for name in bin_names(&manifest) {
            if is_az_name(&name) {
                found.insert(name, member.clone());
            }
        }
    }
    found
}

#[test]
fn the_golden_names_are_the_ones_scripts_test_demo_apps_py_pins_against_the_script() {
    let py = std::fs::read_to_string(repo_root().join("scripts/test_demo_apps.py"))
        .expect("scripts/test_demo_apps.py is readable");
    for line in GOLDEN_AZWIDGETS.lines().chain(GOLDEN_AZCOMPANION.lines()) {
        let escaped = line.replace('\t', "\\t");
        assert!(
            py.contains(&escaped),
            "scripts/test_demo_apps.py does not hold the line {escaped:?}: the golden lines of this test and of that one have to stay the same, \
             because the Rust names and the script's names are only equal as long as both match them"
        );
    }
}

#[test]
fn the_compiled_in_manifest_is_the_file_of_the_repository() {
    let text = std::fs::read_to_string(repo_root().join("scripts/demo_apps.toml"))
        .expect("the manifest is readable");
    assert_eq!(MANIFEST_TOML, text);
    assert_eq!(
        Manifest::parse(&text).expect("it parses").apps.len(),
        manifest().apps.len()
    );
}

#[test]
fn a_key_the_reader_does_not_know_is_ignored_and_a_platform_it_does_not_know_is_an_error() {
    let text = "schema = 1\n\
        [lib.desktop]\nfeatures = \"dist\"\n\
        [[app]]\npackage = \"AzA\"\ndir = \"examples/a\"\ndescription = \"d\"\nplatforms = [\"linux\", \"android\"]\n\
        bundle_id = \"com.x\"\nweight = 3\nsomething_new = [1, 2]\n\
        [app.android]\npermissions = [\"p\"]\n\
        [app.known_failing]\nandroid = \"why\"\n\
        [[app]]\npackage = \"AzB\"\ndir = \"examples/b\"\nname = \"The B\"\ndescription = \"d\"\nplatforms = [\"ios\"]\n\
        docker = true\nneeds = [\"x\", \"y\"]\nmobile_lib = \"mobile\"\n";
    let m = Manifest::parse(text).expect("the manifest parses");
    assert_eq!(m.schema, 1);
    assert_eq!(m.apps.len(), 2);
    let a = &m.apps[0];
    assert_eq!(
        (a.package.as_str(), a.dir.as_str(), a.weight, a.docker),
        ("AzA", "examples/a", 3, false)
    );
    assert_eq!(a.platforms, [Platform::Linux, Platform::Android]);
    assert_eq!(
        a.known_failing.get("android").map(String::as_str),
        Some("why")
    );
    assert_eq!(a.display_name(), "AzA");
    let b = &m.apps[1];
    assert_eq!((b.display_name(), b.weight, b.docker), ("The B", 1, true));
    assert_eq!(b.needs, ["x", "y"]);
    assert_eq!(b.mobile_lib.as_deref(), Some("mobile"));
    assert_eq!(m.problems(), Vec::<String>::new());

    let bad = text.replace("\"ios\"", "\"amiga\"");
    let err = Manifest::parse(&bad).expect_err("an unknown platform is not read as nothing");
    assert!(err.contains("amiga"), "{err}");
    assert!(Manifest::parse("schema = ").is_err());
}

#[test]
fn every_az_package_of_the_workspace_is_an_app_and_every_app_a_package() {
    // Every `[[app]]` of the FILE, the QA-only ones (AzSelfTest) included: `manifest()` holds only the apps of the release
    // page (apps_of_the_release drops the QA-only tables where the file is read), but the workspace has a package for each.
    let table: toml::Table = toml::from_str(MANIFEST_TOML).expect("the manifest parses as toml");
    let rows: Vec<(String, String)> = table["app"]
        .as_array()
        .expect("[[app]] tables")
        .iter()
        .map(|a| {
            (
                a["package"].as_str().expect("a package").to_string(),
                a["dir"].as_str().expect("a dir").to_string(),
            )
        })
        .collect();
    let packages = workspace_az_packages();
    let listed: BTreeSet<&str> = rows.iter().map(|(package, _)| package.as_str()).collect();
    let mut problems = Vec::new();
    for (package, dir) in &packages {
        if !listed.contains(package.as_str()) {
            problems.push(format!(
                "{package} is a package of the workspace ({dir}) but not in scripts/demo_apps.toml: add it with its platforms (an app that does not belong on the page says why in `known_failing`)"
            ));
        }
    }
    for (package, app_dir) in &rows {
        match packages.get(package) {
            None => problems.push(format!(
                "{package} is in scripts/demo_apps.toml but is no AzXxx package of the workspace"
            )),
            Some(dir) if dir != app_dir => problems.push(format!(
                "{package}: dir is {app_dir:?}, the workspace has it at {dir:?}"
            )),
            Some(_) => {}
        }
    }
    println!(
        "{} Az packages in the workspace, {} apps in the manifest ({} of them on the release page)",
        packages.len(),
        rows.len(),
        manifest().apps.len()
    );
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
    assert_eq!(packages.len(), rows.len());
}

#[test]
fn package_binary_and_asset_stem_are_one_string() {
    let m = manifest();
    let root = repo_root();
    let mut problems = Vec::new();
    let mut pending = Vec::new();
    for app in &m.apps {
        let p = &app.package;
        let cargo = cargo_toml(&root.join(&app.dir).join("Cargo.toml"));
        let cargo_package = app.cargo_package.as_deref().unwrap_or(p.as_str());
        if package_name(&cargo) != Some(cargo_package) {
            problems.push(format!(
                "{}/Cargo.toml names the package {:?}, the manifest {cargo_package:?}",
                app.dir,
                package_name(&cargo)
            ));
        }
        let bins = bin_names(&cargo);
        if !bins.is_empty() && !bins.contains(p) {
            // an app whose build is a known failure says why in the manifest, and is not held to what it lacks
            if app.known_failing.is_empty() {
                problems.push(format!("{p} declares [[bin]] {bins:?} and none is named {p}: the staged file and the page would not agree"));
            } else {
                pending.push(p.as_str());
            }
        }
        for column in columns_of(app) {
            let stem = format!("{p}-");
            if !staged_name(app, column).starts_with(&stem)
                || !release_name(app, column).starts_with(&stem)
            {
                problems.push(format!(
                    "{p}: the file of {} does not start with the package name",
                    column.id()
                ));
            }
        }
    }
    println!("apps held to their binary name: {}; exempt while their build is a known failure: {pending:?}", m.apps.len() - pending.len());
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

#[test]
fn every_docker_app_has_a_dockerfile_and_only_they_have_one() {
    let m = manifest();
    let root = repo_root();
    for app in &m.apps {
        let has = root.join(&app.dir).join("Dockerfile").is_file();
        assert_eq!(
            has,
            app.docker,
            "{}: docker = {} in the manifest but {}/Dockerfile {}",
            app.package,
            app.docker,
            app.dir,
            if has { "exists" } else { "does not exist" }
        );
    }
}

#[test]
fn the_release_page_and_the_deploy_keep_no_list_of_apps_of_their_own() {
    let m = manifest();
    for (file, text) in [
        ("doc/src/dllgen/deploy.rs", include_str!("deploy.rs")),
        ("doc/src/main.rs", include_str!("../main.rs")),
    ] {
        for app in &m.apps {
            let quoted = format!("\"{}\"", app.package);
            assert!(
                !text.contains(&quoted),
                "{file} spells {quoted}: the apps come from scripts/demo_apps.toml"
            );
        }
        for old in [
            "const DEMO_APPS",
            "const DESKTOP_ONLY",
            "const ANDROID_READY",
            "const DEMO_OSES",
            "azul-vault",
            "azul-gamepad",
        ] {
            assert!(!text.contains(old), "{file} still has {old}");
        }
    }
    let deploy_source = include_str!("deploy.rs");
    let template = include_str!("../../templates/release-page.template.html");
    assert!(
        deploy_source.contains("demo_apps::demos_section_html(")
            && deploy_source.contains("(\"demos_section\", &demos_section)")
            && template.contains("$$demos_section$$"),
        "the release page does not take its Demos section from the manifest"
    );
}

/// The real manifest with one more `[[app]]` that says `qa_only = true`, what AzSelfTest is: built only as a QA build, never a page row.
fn manifest_text_with_a_qa_only_app() -> String {
    format!(
        "{MANIFEST_TOML}\n[[app]]\npackage = \"AzSelfTestStandIn\"\ndir = \"apps/selftest\"\n\
         description = \"every device capability, one probe each\"\nplatforms = [\"android\", \"ios\"]\n\
         mobile_lib = \"mobile-e2e\"\nqa_only = true\n"
    )
}

#[test]
fn a_qa_only_app_is_no_app_of_the_page() {
    let with = Manifest::parse(&manifest_text_with_a_qa_only_app())
        .expect("the manifest with a QA-only app parses");
    let without = manifest();
    // not listed, not found, not counted, not rendered: the page is the page of the manifest without it
    assert!(with.app("AzSelfTestStandIn").is_none());
    assert_eq!(with.apps.len(), without.apps.len());
    assert_eq!(section(&with), section(&without));
    assert!(!section(&with).contains("AzSelfTestStandIn"));
    assert_eq!(dockerfile_copies(&with), dockerfile_copies(&without));
    assert_eq!(with.problems(), without.problems());
}

#[test]
fn no_qa_only_app_of_the_real_manifest_is_on_the_page() {
    // whichever apps the file marks `qa_only = true` (AzSelfTest, once its crate is in the workspace): none is a row, a link or a count
    let table: toml::Table = toml::from_str(MANIFEST_TOML).expect("the manifest parses as toml");
    let page = section(&manifest());
    let mut qa_only = 0;
    for app in table["app"].as_array().expect("[[app]] tables") {
        if app.get("qa_only").and_then(toml::Value::as_bool) == Some(true) {
            qa_only += 1;
            let package = app["package"].as_str().expect("a package");
            assert!(!page.contains(package), "the page names the QA-only app {package}");
            assert!(manifest().app(package).is_none(), "{package} is an app of the page");
        }
    }
    let listed = table["app"].as_array().map_or(0, Vec::len);
    assert_eq!(manifest().apps.len() + qa_only, listed);
}
