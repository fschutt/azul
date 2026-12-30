//! Every link of azlin/1 goes into the words of libs/links and comes back as it was, and what no link can be has no form.

use std::collections::BTreeSet;

use azlin_links::{Counters, OptionName};
use azlin_regbase::{DropId, ObjectName, RepositoryName, RequestId};
use azlin_wire::values::{SealedTitle, Setting};
use azlin_wire::verbs::{Audience, LinkChange, LinkKind, LinkOption, PartOfObject};

use super::{
    change, grants, object_ref, option_names, parts_of, row_of, what_of, wraps, Named, NoForm,
};
use crate::share_rows::example::{
    all_set, bytes, every_audience, grant, link, none_set, object, parts, shown_request, wrap_of,
};

/// A word that is lost on the way there or back changes a link that nobody has touched: after a pause it would be open for others.
#[test]
fn a_link_that_goes_there_and_back_is_the_same_link() {
    let kinds = [
        LinkKind::File,
        LinkKind::Selection,
        LinkKind::FolderSnapshot,
        LinkKind::FolderLive,
        LinkKind::Version,
    ];
    for audience in every_audience() {
        for kind in kinds {
            for options in [all_set(audience.clone()), none_set(audience.clone())] {
                let parts = parts(vec![wrap_of(5, 80), wrap_of(6, 90)]);
                let now = link(options, kind, parts);
                let row = row_of(&now, Counters::zero()).unwrap();
                let names = Named {
                    manifest: object(9),
                    request: Setting::Is(shown_request()),
                };
                assert_eq!(&what_of(&row, names).unwrap(), now.what.header());
                assert_eq!(
                    &parts_of(&row, now.parts.header()).unwrap(),
                    now.parts.header()
                );
                assert_eq!(row.created_by, now.by);
                assert_eq!(row.created_at, now.made);
                assert_eq!(row.keyed_at, now.keyed);
                assert_eq!(row.revoked_at, now.ended);
            }
        }
    }
}

/// With the record of a password the option is on, and nobody has to say it a second time.
#[test]
fn a_link_has_a_password_when_its_record_is_there() {
    let mut without = parts(Vec::new());
    without.password = Setting::Unset;
    for (parts, has) in [(parts(Vec::new()), true), (without, false)] {
        let now = link(none_set(Audience::Anyone), LinkKind::File, parts);
        let row = row_of(&now, Counters::zero()).unwrap();
        assert_eq!(
            (row.options.password, row.opaque_record.is_some()),
            (has, has)
        );
    }
}

/// Two objects with one name in libs/links would open each other's bytes.
#[test]
fn every_object_has_a_name_of_its_own() {
    let id = azlin_content::PackId::from_bytes([1; 16]);
    let names = vec![
        ObjectName::Pack { id },
        object(1),
        object(2),
        ObjectName::Drop {
            request: RequestId::from_bytes([2; 16]),
            drop: DropId::from_bytes([1; 16]),
        },
        ObjectName::Repository {
            name: RepositoryName::parse("snapshots").unwrap(),
        },
        ObjectName::Repository {
            name: RepositoryName::parse("snapshots-2").unwrap(),
        },
    ];
    let refs: BTreeSet<Vec<u8>> = names
        .iter()
        .map(|name| object_ref(name).unwrap().as_bytes().to_vec())
        .collect();
    assert_eq!(refs.len(), names.len());
}

#[test]
fn what_no_link_can_be_has_no_form() {
    // nobody seals a title into three bytes
    let short = LinkChange::Title {
        to: Setting::Is(SealedTitle::new(vec![1; 3]).unwrap()),
    };
    assert_eq!(change(&short), Err(NoForm("the title")));
    assert!(wraps(&[wrap_of(1, 3)]).is_err());
    // two keys for one person: which of them counts would depend on who reads the list
    let twice = parts(vec![wrap_of(5, 80), wrap_of(5, 90)]);
    let now = link(none_set(Audience::Members), LinkKind::File, twice);
    assert_eq!(
        row_of(&now, Counters::zero()).map(|_| ()),
        Err(NoForm("the list of people"))
    );
}

#[test]
fn a_part_of_an_object_is_the_part_that_was_asked_for() {
    let list = grants(&[grant(2, bytes(100, 50))]).unwrap();
    let range = list.as_slice()[0].range.unwrap();
    assert_eq!((range.start().get(), range.end().get()), (100, 150));
    let list = grants(&[grant(2, PartOfObject::Whole)]).unwrap();
    assert_eq!(list.as_slice()[0].range, None);
}

/// The answer names the options in the order of their numbers, each one once.
#[test]
fn an_answer_names_an_option_once() {
    let names = option_names([OptionName::Slug, OptionName::Audience, OptionName::Slug]);
    assert_eq!(names, vec![LinkOption::Audience, LinkOption::Slug]);
}

/// The list and the request of another link would show its files, or bring what people send to somebody else.
#[test]
fn a_row_takes_only_the_names_that_are_its_own() {
    let now = link(
        none_set(Audience::Anyone),
        LinkKind::File,
        parts(Vec::new()),
    );
    let row = row_of(&now, Counters::zero()).unwrap();
    let hers = Named {
        manifest: object(9),
        request: Setting::Is(shown_request()),
    };
    assert!(what_of(&row, hers.clone()).is_ok());
    let list = Named {
        manifest: object(8),
        ..hers.clone()
    };
    assert_eq!(
        what_of(&row, list),
        Err(NoForm("the list of what it shows"))
    );
    let without = Named {
        request: Setting::Unset,
        ..hers
    };
    assert_eq!(what_of(&row, without), Err(NoForm("the file request")));
}
