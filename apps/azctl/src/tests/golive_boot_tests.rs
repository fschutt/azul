//! Boot media: which images and versions may be saved (checked or active only, the active one
//! first), the servers with the waiting ones first, the proposed names, and the step's status.

use super::*;
use azctl::api::{ConfigSource, ImageRow};
use crate::golive::StepState;

fn image(slug: &str, version: &str, state: &str) -> ImageRow {
    ImageRow {
        image_slug: slug.into(),
        version: version.into(),
        state: state.into(),
        ..ImageRow::default()
    }
}

fn source(server: &str, waiting: bool) -> ConfigSource {
    ConfigSource {
        server: server.into(),
        waiting,
        offsite: true,
        ..ConfigSource::default()
    }
}

#[test]
fn only_checked_or_active_images_are_offered_each_line_once_the_active_version_first() {
    let _words = crate::l10n::in_english();
    let doc = ImagesDoc {
        images: vec![
            image("generic-x86-v1", "v2", "verified"),
            image("generic-x86-v1", "v3", "uploaded"),
            image("generic-x86-v1", "v1", "active"),
            image("arm-v1", "v1", "retired"),
            image("arm-v2", "v1", "active"),
        ],
        prepared: None,
    };
    let lines: Vec<String> = image_lines(Some(&doc)).into_iter().map(|(v, _)| v).collect();
    assert_eq!(lines, vec!["generic-x86-v1", "arm-v2"]);
    let vs = versions(Some(&doc), "generic-x86-v1");
    assert_eq!(vs.iter().map(|(v, _)| v.as_str()).collect::<Vec<_>>(), vec!["v1", "v2"]);
    assert!(vs[0].1.contains("v1") && vs[0].1 != "v1", "the active one says so: {}", vs[0].1);
    assert!(versions(Some(&doc), "arm-v1").is_empty());
    assert!(image_lines(None).is_empty());
}

#[test]
fn the_servers_waiting_for_their_first_start_come_first() {
    let _words = crate::l10n::in_english();
    let boot = BootDoc {
        env: "trial".into(),
        sources: vec![source("s1", false), source("s2", true)],
        waiting: vec!["s2".into()],
    };
    let list = servers(Some(&boot));
    assert_eq!(list[0].0, "s2");
    assert_ne!(list[0].1, "s2", "a waiting server says so");
    assert_eq!(list[1], ("s1".to_string(), "s1".to_string()));
}

#[test]
fn the_media_are_proposed_under_names_that_say_what_they_are() {
    assert_eq!(iso_name("generic-x86-v1", "v3"), "generic-x86-v1-v3.iso");
    assert_eq!(disk_name("s2"), "azlinesp-s2.img");
}

#[test]
fn a_waiting_server_needs_its_boot_media_and_none_registered_needs_none() {
    let _words = crate::l10n::in_english();
    assert_eq!(status(None).state, StepState::Unknown);
    let waiting = BootDoc {
        env: "trial".into(),
        sources: vec![source("s2", true)],
        waiting: vec!["s2".into()],
    };
    let st = status(Some(&waiting));
    assert_eq!(st.state, StepState::ToDo);
    assert!(st.detail.contains("s2"), "{}", st.detail);
    let none = BootDoc::default();
    assert_eq!(status(Some(&none)).state, StepState::NotNeeded);
    let started = BootDoc {
        env: "trial".into(),
        sources: vec![source("s1", false)],
        waiting: Vec::new(),
    };
    assert_eq!(status(Some(&started)).state, StepState::Done);
}
