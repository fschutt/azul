//! The runbooks' shape: every one has a name of its own and steps, and every step that sends the
//! operator somewhere names a sub-page the page has. No window.

use super::*;

#[test]
fn every_runbook_has_a_name_of_its_own_and_steps() {
    let mut names: Vec<&str> = ALL.iter().map(|r| r.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), ALL.len(), "a name twice");
    for r in ALL {
        assert!(!r.steps.is_empty(), "{}: no steps", r.name);
        assert!(r.title.starts_with("azctl-rb-") && r.when.starts_with("azctl-rb-"), "{}", r.name);
    }
    assert_eq!(find("disk-dies").map(|(_, r)| r.steps.len()), Some(5));
    assert!(find("nothing").is_none());
}

#[test]
fn every_step_sends_the_operator_to_a_sub_page_the_page_has() {
    for r in ALL {
        for st in r.steps {
            if let Some((page, section)) = st.go {
                let n = page.sections().len();
                assert!(
                    section == 0 || section < n,
                    "{}: {} has no sub-page {section}",
                    r.name,
                    page.name()
                );
            }
        }
    }
}
