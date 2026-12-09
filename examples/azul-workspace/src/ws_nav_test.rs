use super::*;

#[test]
fn every_section_has_a_row_a_tag_and_at_least_one_tab() {
    assert_eq!(SECTIONS.len(), SECTION_COUNT);
    assert_eq!(SECTION_COUNT, 9);
    for (i, def) in SECTIONS.iter().enumerate() {
        assert_eq!(def.section.tag(), i + 1);
        assert_eq!(Section::from_tag(i + 1), Some(def.section));
        assert!(!def.views.is_empty());
        assert!(def.id.starts_with("workspace-nav-"));
    }
}

#[test]
fn a_tag_of_none_or_out_of_range_is_no_section() {
    assert_eq!(Section::from_tag(0), None);
    assert_eq!(Section::from_tag(10), None);
}

#[test]
fn a_view_index_past_the_last_tab_is_the_last_tab() {
    assert_eq!(Section::Servers.view_at(0), View::Servers);
    assert_eq!(Section::Servers.view_at(1), View::Versions);
    assert_eq!(Section::Servers.view_at(3), View::Activity);
    assert_eq!(Section::Servers.view_at(4), View::Order);
    assert_eq!(Section::Servers.view_at(99), View::Order);
    assert_eq!(Section::Overview.view_at(5), View::Overview);
}

#[test]
fn the_plan_marks_the_open_section_and_the_levels() {
    let levels = [Level::Ok, Level::Warn, Level::Fail, Level::Ok, Level::Ok, Level::Ok, Level::Ok, Level::Ok, Level::Ok];
    let plan = rows(Section::Domains, &levels);
    assert_eq!(plan.iter().filter(|r| r.selected).count(), 1);
    assert!(plan[2].selected);
    assert_eq!(plan[0].state, None);
    assert_eq!(plan[1].state.map(|s| s.0), Some("warning"));
    assert_eq!(plan[2].state.map(|s| s.0), Some("error"));
}

#[test]
fn people_runners_and_pages_have_a_row_each_before_updates() {
    let names: Vec<&str> = SECTIONS.iter().map(|def| def.section.name()).collect();
    assert_eq!(names, ["overview", "servers", "domains", "mail", "people", "runners", "pages", "updates", "settings"]);
    assert_eq!(Section::People.views(), &[View::People, View::Groups, View::Permissions]);
    assert_eq!(Section::Runners.views(), &[View::Runners, View::Secrets, View::Agents, View::Compute]);
    assert_eq!(Section::Pages.views(), &[View::Pages, View::PagesVms, View::Links]);
}
