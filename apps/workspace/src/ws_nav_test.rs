use super::*;

/// The words of a key in a language where a section and its first view may share a name: the last word of the key.
fn last_word(key: &str) -> String {
    key.rsplit('-').next().unwrap_or(key).to_string()
}

fn fine() -> [Level; SECTION_COUNT] {
    [Level::Ok; SECTION_COUNT]
}

fn plan(open: (Section, usize), rail: bool) -> Vec<Row> {
    sidebar_rules::tree(&pages(&fine(), |section| section.views().to_vec(), last_word), (open.0.index(), open.1), rail)
}

#[test]
fn every_section_has_a_row_a_place_and_at_least_one_view() {
    assert_eq!(SECTIONS.len(), SECTION_COUNT);
    assert_eq!(SECTION_COUNT, 10);
    for (i, def) in SECTIONS.iter().enumerate() {
        assert_eq!(def.section.index(), i);
        assert_eq!(of_tag(sidebar_rules::page_tag(i, None)), Some((def.section, None)));
        assert_eq!(of_tag(sidebar_rules::page_tag(i, Some(1))), Some((def.section, Some(1))));
        assert!(!def.views.is_empty());
        assert!(def.id.starts_with("workspace-nav-"));
    }
}

#[test]
fn a_tag_of_none_or_out_of_range_is_no_section() {
    assert_eq!(of_tag(0), None);
    assert_eq!(of_tag(sidebar_rules::page_tag(SECTION_COUNT, None)), None);
}

#[test]
fn every_view_of_every_section_shows_in_the_sidebar_and_nothing_folds() {
    let rows = plan((Section::Overview, 0), false);
    for def in &SECTIONS {
        assert!(rows.iter().any(|row| row.dom_id == def.id), "{} has a row", def.id);
    }
    // the records are the page of a domain, opened from the list of the domains
    assert!(rows.iter().all(|row| row.label != "names"));
    // the keys are opened from the settings and from a server
    assert!(rows.iter().all(|row| row.label != "keys"));
    assert!(rows.iter().all(|row| row.disclosure.is_none()));
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels[..3], ["overview", "graphs", "alerts"]);
    for word in ["mailboxes", "groups", "permissions", "secrets", "links", "apps", "general", "account", "notices", "channel", "storage", "advanced"] {
        assert!(labels.contains(&word), "{word} has a row");
    }
}

#[test]
fn a_first_view_of_another_name_has_a_row_of_its_own() {
    let rows = plan((Section::Settings, 0), false);
    let settings = rows.iter().position(|row| row.label == "settings").unwrap_or(usize::MAX);
    assert_eq!(rows[settings + 1].label, "general");
    assert!(rows[settings + 1].selected && !rows[settings].selected);
}

/// The owner's complaint: a press on "Mail" threw him to the mailboxes. The name of an area opens the page of the area.
#[test]
fn the_name_of_an_area_opens_its_own_page() {
    for (section, first_below) in [(Section::Mail, "mailboxes"), (Section::Updates, "apps")] {
        let rows = plan((section, 0), false);
        let at = rows.iter().position(|row| row.dom_id == section.def().id).unwrap_or(usize::MAX);
        assert!(rows[at].selected, "{}", section.name());
        assert_eq!(rows[at + 1].label, first_below, "{}", section.name());
    }
}

#[test]
fn the_open_view_is_the_one_selected_row_and_on_the_rail_its_section_is() {
    let rows = plan((Section::Updates, 1), false);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["apps"]);
    let rows = plan((Section::Servers, 0), true);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["servers"]);
    let is_section = |row: &Row| SECTIONS.iter().any(|def| row.dom_id == def.id);
    assert!(rows.iter().all(|row| row.in_rail == is_section(row)), "the rail holds the sections and nothing else");
}

#[test]
fn a_row_says_which_section_and_view_it_opens() {
    let rows = plan((Section::Overview, 0), false);
    let boxes = rows.iter().find(|row| row.label == "mailboxes").map(|row| of_tag(row.tag));
    assert_eq!(boxes, Some(Some((Section::Mail, Some(1)))));
    let mail = rows.iter().find(|row| row.label == "mail").map(|row| of_tag(row.tag));
    assert_eq!(mail, Some(Some((Section::Mail, None))));
    let updates = rows.iter().find(|row| row.label == "channel").map(|row| (of_tag(row.tag), row.dom_id.clone()));
    assert_eq!(updates, Some((Some((Section::Settings, Some(3))), "workspace-nav-settings-3".to_string())));
}

#[test]
fn the_networks_have_a_row_while_there_are_some() {
    let with = |section: Section| {
        let mut views = section.views().to_vec();
        if section == Section::Servers {
            views.push(View::Networks);
        }
        views
    };
    let rows = sidebar_rules::tree(&pages(&fine(), with, last_word), (0, 0), false);
    assert_eq!(rows.iter().filter(|row| row.label == "networks").count(), 1);
    assert_eq!(plan((Section::Overview, 0), false).iter().filter(|row| row.label == "networks").count(), 0);
}

#[test]
fn the_databases_are_one_row_with_no_sub_page() {
    let rows = plan((Section::Databases, 0), false);
    let at = rows.iter().position(|row| row.label == "databases").unwrap_or(usize::MAX);
    assert_eq!(rows.iter().filter(|row| row.label == "databases").count(), 1);
    assert!(rows[at].selected && rows[at].dom_id == "workspace-nav-databases");
    assert_eq!(rows[at + 1].label, "servers");
    assert_eq!(of_tag(rows[at].tag), Some((Section::Databases, None)));
}

#[test]
fn a_view_index_past_the_last_tab_is_the_last_tab() {
    assert_eq!(Section::Servers.view_at(0), View::Servers);
    assert_eq!(Section::Servers.view_at(99), View::Servers);
    assert_eq!(Section::Overview.view_at(5), View::Alerts, "the Overview has three tabs now: Overview, Graphs, Alerts");
}

#[test]
fn a_section_that_needs_a_look_says_so_at_the_end_of_its_row() {
    let mut levels = fine();
    levels[1] = Level::Warn;
    levels[2] = Level::Fail;
    let plan = pages(&levels, |section| section.views().to_vec(), last_word);
    assert_eq!(plan[0].row.glyph, None);
    assert_eq!(plan[1].row.glyph.as_ref().map(|glyph| glyph.icon), Some("warning"));
    assert_eq!(plan[2].row.glyph.as_ref().map(|glyph| (glyph.icon, glyph.tip.as_str())), Some(("error", "fail")));
}

#[test]
fn the_areas_stand_in_the_order_in_which_one_sets_things_up() {
    let names: Vec<&str> = SECTIONS.iter().map(|def| def.section.name()).collect();
    assert_eq!(names, ["overview", "domains", "mail", "pages", "people", "databases", "servers", "runners", "updates", "settings"]);
    assert_eq!(Section::Databases.views(), &[View::Databases]);
    assert_eq!(Section::People.views(), &[View::People, View::Groups, View::Permissions]);
    assert_eq!(Section::Runners.views(), &[View::CiJobs, View::Runs, View::Secrets, View::Runners, View::Agents, View::Stores, View::Times]);
    assert_eq!(Section::Pages.views(), &[View::Pages, View::Links, View::Requests, View::SiteVisitors, View::SiteLoad, View::SiteMonitor, View::SiteVersions, View::SiteHealth, View::SiteChanges, View::SiteKeys]);
}

/// The page of the runners was a row "CI" below the area "CI", so nobody saw what it is. Only the first page of an area may have its name: it has no row of
/// its own.
#[test]
fn no_row_below_an_area_has_the_name_of_the_area() {
    let _words = crate::l10n::in_english();
    for def in &SECTIONS {
        for view in &def.views[1..] {
            assert_ne!(azul_appkit::l10n::t(view.name()), azul_appkit::l10n::t(def.name), "{view:?}");
        }
    }
    assert_eq!(azul_appkit::l10n::t(View::Runners.name()), "Runners");
}

#[test]
fn the_graphs_stand_once() {
    let with_graphs: Vec<Section> = Section::all().filter(|section| section.views().contains(&View::Graphs)).collect();
    assert_eq!(with_graphs, [Section::Overview]);
    assert_eq!(Section::Overview.views(), &[View::Overview, View::Graphs, View::Alerts]);
    assert_eq!(Section::Servers.views(), &[View::Servers]);
    assert_eq!(Section::Domains.views(), &[View::Domains, View::Names]);
    assert_eq!(Section::Mail.views()[..4], [View::Mail, View::Mailboxes, View::Health, View::Sync]);
    assert_eq!(Section::Updates.views(), &[View::Updates, View::Apps, View::Fleet]);
    assert_eq!(Section::Settings.views(), &[View::General, View::Account, View::Notices, View::Channel, View::Storage, View::Advanced, View::Keys]);
}

/// A page is opened by many buttons, and the sidebar brings its row into sight: the row is named as the tree names it.
#[test]
fn the_row_of_every_page_is_found_by_its_id() {
    let rows = plan((Section::Overview, 0), false);
    let folded = plan((Section::Overview, 0), true);
    for def in &SECTIONS {
        for tab in 0..def.views.len() {
            let ids = row_ids(def.section, tab, last_word);
            assert!(rows.iter().any(|row| row.dom_id == ids[0]), "{ids:?}");
            // a page without a row is found by the one of its section
            assert_eq!(ids.len(), 1 + usize::from(def.views[tab].has_row() && (tab != 0 || last_word(def.views[tab].name()) != last_word(def.name))));
            assert!(folded.iter().any(|row| row.in_rail && ids.last() == Some(&row.dom_id)), "{ids:?}");
        }
    }
}

/// The keys are a page of the settings: the row of the settings is the open one while they show.
#[test]
fn a_page_without_a_row_marks_the_row_of_its_section() {
    let keys = Section::Settings.views().iter().position(|view| *view == View::Keys).unwrap_or(usize::MAX);
    let rows = plan((Section::Settings, keys), false);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["settings"]);
}

/// The table: which section is for whom. Before the question is answered it is nothing but what is for all.
#[test]
fn every_section_is_for_somebody_and_every_answer_has_its_list() {
    let list = |wants: &[Want]| Section::all().filter(|section| section.is_for().fits(&Wants::of(wants))).map(Section::name).collect::<Vec<_>>();
    assert_eq!(list(&[]), ["overview", "domains", "settings"]);
    assert_eq!(list(&[Want::Office]), ["overview", "domains", "mail", "people", "settings"]);
    assert_eq!(list(&[Want::Team]), list(&[Want::Office]));
    assert_eq!(list(&[Want::Website]), ["overview", "domains", "pages", "settings"]);
    assert_eq!(list(&[Want::Office, Want::Website]), ["overview", "domains", "mail", "pages", "people", "settings"]);
    assert_eq!(list(&[Want::Software]), ["overview", "domains", "pages", "databases", "servers", "runners", "updates", "settings"]);
    assert_eq!(list(&[Want::Companies]), ["overview", "domains", "mail", "pages", "people", "servers", "updates", "settings"]);
    assert_eq!(list(&[Want::Everything]).len(), SECTION_COUNT);
    for section in Section::all() {
        assert!(Want::ANSWERS.iter().any(|want| section.is_for().fits(&Wants::of(&[*want]))), "{}", section.name());
    }
}

/// A section that is listed has a view to open, whoever looks at it.
#[test]
fn every_section_has_a_view_for_everybody() {
    for section in Section::all() {
        for want in Want::ALL {
            assert!(section.views().iter().any(|view| view.is_for().fits(&Wants::of(&[want]))), "{} for {}", section.name(), want.name());
        }
        assert!(section.views().iter().all(|view| view.is_for().fits(&Wants::of(&[Want::Everything]))));
    }
}

/// Seven rows of the sidebar were about one website, and each asked first which one.
#[test]
fn the_pages_of_one_website_have_no_row_in_the_sidebar() {
    let with_a_row: Vec<View> = Section::Pages.views().iter().copied().filter(|view| view.has_row()).collect();
    assert_eq!(with_a_row, [View::Pages, View::Links, View::Requests]);
    // each of them is a tab, and none stands under two
    use crate::ws_site_ui::SiteTab;
    let of_tabs: Vec<View> = SiteTab::ALL.iter().flat_map(|tab| tab.views()).copied().filter(|view| *view != View::Pages).collect();
    for view in Section::Pages.views().iter().filter(|view| view.is_of_a_website()) {
        assert_eq!(of_tabs.iter().filter(|one| *one == view).count(), 1, "{view:?}");
    }
}

/// What a shop has in its sidebar, view by view.
#[test]
fn a_shop_and_a_team_see_no_view_of_an_administrator() {
    let views = |wants: &[Want]| {
        let wants = Wants::of(wants);
        let of = |section: Section| section.views().iter().filter(|view| view.is_for().fits(&wants)).copied().collect::<Vec<_>>();
        Section::all().filter(|section| section.is_for().fits(&wants)).flat_map(of).collect::<Vec<View>>()
    };
    assert_eq!(views(&[Want::Office]), [View::Overview, View::Domains, View::Mail, View::Mailboxes, View::Sync, View::People, View::Groups, View::General, View::Account, View::Notices, View::Channel]);
    assert_eq!(views(&[Want::Website]), [View::Overview, View::Domains, View::Pages, View::General, View::Account, View::Notices, View::Channel]);
}

#[test]
fn the_row_that_lists_everything_is_no_page() {
    assert_eq!(of_tag(ALL_TAG), None);
}
