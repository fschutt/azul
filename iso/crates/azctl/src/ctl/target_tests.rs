//! A destructive action names what it acts on, and nothing sets the flag by hand (REVIEW28
//! X-AR4-25).

use azlin_proto::pins::gate::{Allow, Gate, Needle, Root};
use serde_json::json;

use super::*;
use crate::ctl::out::Action;

fn server(n: u32) -> Target {
    Target::own(TargetKind::Server, format!("server #{n}"))
}

/// A destructive action cannot be built without a target: the list is a type that is never empty,
/// and a command that finds nothing to destroy asks for a plain action instead.
#[test]
fn x_ar4_25_a_destructive_action_cannot_be_built_without_targets() {
    assert!(Targets::of(Vec::new()).is_none());
    assert!(Targets::of(std::iter::empty()).is_none());
    let two = Targets::of([server(1), server(2)]).expect("two targets");
    assert_eq!(two.as_slice().len(), 2);

    let a = Action::destructive("node wipe", true, "Wipe two servers", two);
    assert!(a.destructive);
    assert_eq!(a.targets.len(), 2);
    assert_eq!(a.targets[1].words, "server #2");

    // none found: a plain action, not destructive, with no targets
    let plain = Action::destroying("lb sync", true, "Nothing to delete", None);
    assert!(!plain.destructive);
    assert!(plain.targets.is_empty());
    // something found: the same call makes the destructive one
    let some = Action::destroying(
        "lb sync",
        true,
        "Delete a record",
        Targets::of([Target::new(TargetKind::Record, "n1.s3.example A")]),
    );
    assert!(some.destructive);
    assert_eq!(some.targets[0].claim, Claim::Unknown, "named, not checked");
}

/// The document lists the targets as the confirm shows them: kind, words, whose.
#[test]
fn x_ar4_25_the_action_document_lists_its_targets_as_kind_words_and_claim() {
    let a = Action::destructive(
        "dev down",
        true,
        "Wipe the local environment",
        Targets::one(
            Target::new(TargetKind::Folder, "the state folder /var/azlin").claimed(Claim::Foreign),
        ),
    );
    let v = serde_json::to_value(&a).unwrap();
    assert_eq!(v["destructive"], true);
    assert_eq!(
        v["targets"],
        json!([{ "kind": "folder", "words": "the state folder /var/azlin", "claim": "foreign" }])
    );
    // every kind and claim is a snake_case word the GUI can switch on
    for (kind, word) in [
        (TargetKind::Server, "server"),
        (TargetKind::Node, "node"),
        (TargetKind::Disk, "disk"),
        (TargetKind::Bucket, "bucket"),
        (TargetKind::Drive, "drive"),
        (TargetKind::Database, "database"),
        (TargetKind::Folder, "folder"),
        (TargetKind::Key, "key"),
        (TargetKind::Record, "record"),
        (TargetKind::Name, "name"),
        (TargetKind::Link, "link"),
        (TargetKind::Provider, "provider"),
    ] {
        assert_eq!(serde_json::to_value(kind).unwrap(), word);
    }
    for (claim, word) in [
        (Claim::Own, "own"),
        (Claim::Free, "free"),
        (Claim::Foreign, "foreign"),
        (Claim::Unknown, "unknown"),
    ] {
        assert_eq!(serde_json::to_value(claim).unwrap(), word);
    }
}

// ---- no flag set by hand ------------------------------------------------------------------------

const BY_HAND: &str = ".destructive = ";

const CONVERT: &str = "a file of another lane (X-AR4-25): its `.destructive = ` becomes `Action::destructive` / `Action::destroying` with the targets the plan names when that lane next touches it; lower this count then";

/// Where `.destructive = ` still stands: the constructor itself, and the plans of files whose lane
/// has not converted them yet.
const SETTERS: &[Allow] = &[
    Allow::exactly(
        "iso/crates/azctl/src/ctl/out.rs",
        BY_HAND,
        1,
        "Action::destructive, the one place the flag is set",
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/release.rs", BY_HAND, 1, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/payments.rs", BY_HAND, 1, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/incident.rs", BY_HAND, 2, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/cash.rs", BY_HAND, 1, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/disklife.rs", BY_HAND, 2, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/image.rs", BY_HAND, 2, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/devsim.rs", BY_HAND, 1, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/fleet.rs", BY_HAND, 2, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/drives.rs", BY_HAND, 2, CONVERT),
    Allow::exactly(
        "iso/crates/azctl/src/ctl/node_admin.rs",
        BY_HAND,
        2,
        CONVERT,
    ),
    Allow::exactly("iso/crates/azctl/src/ctl/relkey.rs", BY_HAND, 2, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/map.rs", BY_HAND, 1, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/archive.rs", BY_HAND, 1, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/prices.rs", BY_HAND, 2, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/sites.rs", BY_HAND, 2, CONVERT),
    Allow::exactly("iso/crates/azctl/src/ctl/secrets.rs", BY_HAND, 1, CONVERT),
];

/// X-AR4-25: `destructive` was a boolean set by hand at 35 sites, and a destructive plan could name
/// nothing it destroys. A new hand-set flag fails here until it is `Action::destructive` with its
/// targets; the allowances are the plans of files not converted yet, and only fall.
#[test]
fn x_ar4_25_no_new_destructive_flag_is_set_by_hand() {
    Gate {
        name: "Action.destructive set by hand",
        roots: &[Root {
            dir: "iso/crates/azctl/src",
            min_files: 100,
        }],
        needles: vec![Needle::text(
            BY_HAND,
            &[
                "    a.destructive = true;",
                "    action.destructive = !plan.deletes.is_empty();",
            ],
            &[
                "    let destructive = true;",
                "    if a.destructive == true {}",
                "        destructive: true,",
            ],
        )],
        allows: SETTERS,
    }
    .run();
}
