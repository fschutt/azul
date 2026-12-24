use std::path::PathBuf;

use azul_appkit::azlin_config::AzlinConfig;
use azworkspace_core::{
    checks::{Fix, Level},
    words::Words,
};

use super::*;
use crate::{
    has_id,
    ws_lines::{CodeNeed, Kind, Place},
    Manager,
};

fn line(id: &str, level: Level, fix: Option<Fix>) -> Line {
    Line {
        id: id.to_string(),
        level,
        source: "web-1".to_string(),
        words: Words::new("azworkspace-line-install-open"),
        fix,
        place: Place::Server("srv-1".to_string()),
    }
}

fn manager() -> Manager {
    let (config, _) = AzlinConfig::parse("{}");
    Manager::for_test(PathBuf::from("/azworkspace-test-nothing-is-written-here/config.json"), config.updates)
}

#[test]
fn one_thing_is_said_by_itself_and_several_are_counted_at_the_bell() {
    let fine = line("a", Level::Ok, None);
    let warns = line("b", Level::Warn, None);
    let fails = line("c", Level::Fail, Some(Fix::RestartService));
    let begun = line("server:srv-1:install", Level::Warn, Some(Fix::InstallAgain));
    let of = View::Domains;
    assert_eq!(open_of(&[], of), Open::Nothing);
    assert_eq!(open_of(&[fine.clone()], of), Open::Nothing);
    assert_eq!(open_of(&[fine.clone(), warns.clone()], of), Open::One(&warns));
    // the worst one, wherever it stands
    assert_eq!(open_of(&[fine, warns.clone(), fails.clone()], of), Open::Several { worst: &fails, count: 2 });
    // a step of the setup that is not finished is said when nothing is wrong, and never counted
    assert_eq!(open_of(&[begun.clone()], of), Open::One(&begun));
    assert_eq!(open_of(&[begun.clone(), warns.clone()], of), Open::One(&warns));
    assert_eq!(open_of(&[begun], View::Overview), Open::Nothing);
}

#[test]
fn the_foot_is_there_only_when_it_has_something_to_say() {
    let _words = crate::l10n::in_english();
    let (mut m, app) = (manager(), RefAny::new(()));
    m.ws.open_section(Section::Domains);
    assert!(!has_id(&foot(&m.ws, &app, &[]), "workspace-footer"), "all is well: no line at all");

    let one = [line("a", Level::Warn, None)];
    let shown = foot(&m.ws, &app, &one);
    assert!(has_id(&shown, "workspace-foot-open") && has_id(&shown, "workspace-foot-settle") && !has_id(&shown, "workspace-foot-bell"));
    let two = [line("a", Level::Warn, None), line("b", Level::Fail, None)];
    assert!(has_id(&foot(&m.ws, &app, &two), "workspace-foot-bell"));

    // the Overview and the alerts have the list on their page: it is not said twice
    m.ws.open_section(Section::Overview);
    assert!(!has_id(&foot(&m.ws, &app, &two), "workspace-footer"));
    m.ws.open_view(FAULTS.0, FAULTS.1);
    assert!(!has_id(&foot(&m.ws, &app, &two), "workspace-footer"));
}

/// "Mail server: ..." names the thing, and its button what happens. "Look" and "OK" name nothing.
#[test]
fn every_line_has_a_button_that_says_what_it_does() {
    let _words = crate::l10n::in_english();
    assert_eq!(sentence(&line("a", Level::Warn, None)), format!("web-1: {}", azul_appkit::l10n::t("azworkspace-line-install-open")));
    assert_eq!(line("a", Level::Warn, None).button(), "azworkspace-open-server");
    assert_eq!(line("a", Level::Fail, Some(Fix::RestartService)).button(), "azworkspace-fix-restart");
    // only the company of the server can do it: the page of the server says how
    assert_eq!(line("a", Level::Fail, Some(Fix::AtTheHost)).button(), "azworkspace-open-server");
}

/// The first walk of a new person: her own unfinished setup was shown as a fault, in yellow, at three places.
#[test]
fn what_was_only_begun_is_no_fault() {
    let begun = line("server:srv-1:install", Level::Warn, Some(Fix::InstallAgain));
    assert_eq!((begun.kind(), begun.button()), (Kind::Begun, "azworkspace-line-install-continue"));
    assert!(crate::ws_lines::section_levels(&[begun]).iter().all(|level| *level == Level::Ok), "no mark at its section");
    let stopped = line("server:srv-1:install", Level::Fail, Some(Fix::InstallAgain));
    assert_eq!((stopped.kind(), stopped.button()), (Kind::Fault, "azworkspace-fix-install-again"));
    let none = Line { place: Place::Recovery(CodeNeed::Missing), ..line("a", Level::Warn, None) };
    let dead = Line { place: Place::Recovery(CodeNeed::Dead), ..line("a", Level::Warn, None) };
    assert_eq!((none.kind(), dead.kind()), (Kind::Begun, Kind::Fault));
}
