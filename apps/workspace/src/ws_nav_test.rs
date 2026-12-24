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
    let views: usize = SECTIONS.iter().map(|def| def.views.len()).sum();
    // Overview, Servers, Domains, People, Runners, Pages and Databases begin with a view of their own name: their row stands for it
    assert_eq!(rows.len(), SECTION_COUNT + views - 7);
    assert!(rows.iter().all(|row| row.disclosure.is_none()));
    let labels: Vec<&str> = rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels[..3], ["overview", "graphs", "alerts"]);
    for word in ["versions", "keys", "names", "mailboxes", "setup", "groups", "permissions", "secrets", "links", "apps", "channel", "storage", "services", "language"] {
        assert!(labels.contains(&word), "{word} has a row");
    }
}

#[test]
fn a_first_view_of_another_name_has_a_row_of_its_own() {
    let rows = plan((Section::Mail, 0), false);
    let mail = rows.iter().position(|row| row.label == "mail").unwrap_or(usize::MAX);
    assert_eq!(rows[mail + 1].label, "mailboxes");
    assert!(rows[mail + 1].selected && !rows[mail].selected);
    let rows = plan((Section::Servers, 0), false);
    let servers = rows.iter().position(|row| row.label == "servers").unwrap_or(usize::MAX);
    assert_eq!(rows[servers + 1].label, "versions", "Servers in Servers is the section's own row");
    assert!(rows[servers].selected);
}

#[test]
fn the_open_view_is_the_one_selected_row_and_on_the_rail_its_section_is() {
    let rows = plan((Section::Servers, 2), false);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["keys"]);
    let rows = plan((Section::Servers, 2), true);
    let selected: Vec<&str> = rows.iter().filter(|row| row.selected).map(|row| row.label.as_str()).collect();
    assert_eq!(selected, ["servers"]);
    assert_eq!(rows.iter().filter(|row| row.in_rail).count(), SECTION_COUNT, "the rail holds the sections and nothing else");
}

#[test]
fn a_row_says_which_section_and_view_it_opens() {
    let rows = plan((Section::Overview, 0), false);
    let keys = rows.iter().find(|row| row.label == "keys").map(|row| of_tag(row.tag));
    assert_eq!(keys, Some(Some((Section::Servers, Some(2)))));
    let mail = rows.iter().find(|row| row.label == "mail").map(|row| of_tag(row.tag));
    assert_eq!(mail, Some(Some((Section::Mail, None))));
    let services = rows.iter().find(|row| row.label == "services").map(|row| (of_tag(row.tag), row.dom_id.clone()));
    assert_eq!(services, Some((Some((Section::Settings, Some(1))), "workspace-nav-settings-1".to_string())));
}

#[test]
fn the_networks_of_a_section_have_a_row_while_the_section_has_them() {
    let with = |section: Section| {
        let mut views = section.views().to_vec();
        if section == Section::Pages {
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
    assert_eq!(rows[at + 1].label, "updates");
    assert_eq!(of_tag(rows[at].tag), Some((Section::Databases, None)));
}

#[test]
fn a_view_index_past_the_last_tab_is_the_last_tab() {
    assert_eq!(Section::Servers.view_at(0), View::Servers);
    assert_eq!(Section::Servers.view_at(1), View::Versions);
    assert_eq!(Section::Servers.view_at(3), View::Activity);
    assert_eq!(Section::Servers.view_at(4), View::Order);
    assert_eq!(Section::Servers.view_at(5), View::Graphs, "the Servers section has a last tab, Graphs");
    assert_eq!(Section::Servers.view_at(99), View::Graphs);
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
fn people_runners_pages_and_databases_have_a_row_each_before_updates() {
    let names: Vec<&str> = SECTIONS.iter().map(|def| def.section.name()).collect();
    assert_eq!(names, ["overview", "servers", "domains", "mail", "people", "runners", "pages", "databases", "updates", "settings"]);
    assert_eq!(Section::Databases.views(), &[View::Databases]);
    assert_eq!(Section::People.views(), &[View::People, View::Groups, View::Permissions]);
    assert_eq!(Section::Runners.views(), &[View::Runners, View::Runs, View::Secrets, View::Agents, View::Stores, View::Times, View::CiJobs]);
    assert_eq!(Section::Pages.views(), &[View::Pages, View::PagesVms, View::Links, View::Requests, View::SiteVisitors, View::SiteLoad, View::SiteMonitor, View::SiteVersions, View::SiteHealth, View::SiteChanges, View::SiteKeys]);
}

#[test]
fn the_graphs_tab_comes_last_in_each_section_that_has_numbers_and_no_old_tab_moved() {
    for section in [Section::Servers, Section::Domains, Section::Mail] {
        assert_eq!(section.views().last(), Some(&View::Graphs), "{}", section.name());
    }
    assert_eq!(Section::Overview.views(), &[View::Overview, View::Graphs, View::Alerts]);
    assert_eq!(Section::Servers.views()[..4], [View::Servers, View::Versions, View::Keys, View::Activity]);
    assert_eq!(Section::Domains.views()[..2], [View::Domains, View::Names]);
    assert_eq!(Section::Mail.views()[..4], [View::Mailboxes, View::Setup, View::Health, View::Sync]);
    assert!(Section::Updates.views().iter().chain(Section::Settings.views()).all(|v| *v != View::Graphs && *v != View::Alerts));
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
            assert!(folded.iter().any(|row| row.in_rail && ids.last() == Some(&row.dom_id)), "{ids:?}");
        }
    }
}

/// The table: which section is for whom. The experienced see all of them, and before the question is answered nothing but what is for all.
#[test]
fn every_section_is_for_somebody_and_every_answer_has_its_list() {
    let list = |who: Who| Section::all().filter(|section| section.is_for().fits(who)).map(Section::name).collect::<Vec<_>>();
    assert_eq!(list(Who::NotSaid), ["overview", "updates", "settings"]);
    assert_eq!(list(Who::Business), ["overview", "domains", "mail", "people", "pages", "updates", "settings"]);
    assert_eq!(list(Who::Team), ["overview", "mail", "people", "updates", "settings"]);
    assert_eq!(list(Who::Builder), ["overview", "servers", "domains", "runners", "pages", "databases", "updates", "settings"]);
    assert_eq!(list(Who::Experienced).len(), SECTION_COUNT);
    for section in Section::all() {
        assert!([Who::Business, Who::Team, Who::Builder].iter().any(|who| section.is_for().fits(*who)), "{}", section.name());
    }
}

/// A section that is listed has a view to open, whoever looks at it.
#[test]
fn every_section_has_a_view_for_everybody() {
    for section in Section::all() {
        for who in Who::ANSWERS {
            assert!(section.views().iter().any(|view| view.is_for().fits(who)), "{} for {}", section.name(), who.name());
        }
        assert!(section.views().iter().all(|view| view.is_for().fits(Who::Experienced)));
    }
}

/// What a shop has in its sidebar, view by view.
#[test]
fn a_shop_and_a_team_see_no_view_of_an_administrator() {
    let views = |who: Who| {
        let of = |section: Section| section.views().iter().filter(|view| view.is_for().fits(who)).copied().collect::<Vec<_>>();
        Section::all().filter(|section| section.is_for().fits(who)).flat_map(of).collect::<Vec<View>>()
    };
    assert_eq!(views(Who::Business), [View::Overview, View::Domains, View::Mailboxes, View::People, View::Pages, View::SiteVisitors, View::Apps, View::Services, View::Language]);
    assert_eq!(views(Who::Team), [View::Overview, View::Mailboxes, View::People, View::Groups, View::Apps, View::Services, View::Language]);
}

#[test]
fn the_row_that_lists_everything_is_no_page() {
    assert_eq!(of_tag(ALL_TAG), None);
}
