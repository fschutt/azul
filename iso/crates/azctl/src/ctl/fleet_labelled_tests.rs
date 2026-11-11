//! What azctl hands the provisioning script about disks that carry a node's label (REVIEW28 C2-4,
//! step C). The script has a wall of its own for what the registry cannot see (another
//! environment's node, a node nobody registered, a script run by hand): it formats such a disk only
//! when azctl says the server held a node that is gone (`WIPE_LABELLED=1`) or keeps the node's
//! volumes (`KEEP_DATA=1`). The script's side is `provision_script_tests.rs` and the whole-script
//! run in `trial_tests.rs`; this is the side that decides what to say.

use std::path::Path;

use super::*;
use crate::ctl::target;

fn boot() -> BootDisk {
    BootDisk {
        device: "/dev/disk/by-id/nvme-boot".into(),
        data: true,
        meta: None,
    }
}

/// What a dry run of [`flash`] says it would run on the rescue system, for `claim` and `labelled`.
fn dry_run(claim: &Claimed<Server>, labelled: Labelled) -> String {
    dry_run_with(claim, labelled, Vec::new())
}

/// The same, with the disks of other nodes (`(node, serial)`) the walls carry.
fn dry_run_with(
    claim: &Claimed<Server>,
    labelled: Labelled,
    foreign: Vec<(String, String)>,
) -> String {
    let out = super::super::test_io::Captured::default();
    let io = crate::Io::new(out.clone(), out.clone());
    let (_run, _entered) = crate::ctx::begin(io);
    flash(
        claim,
        Path::new("/cache/generic-x86-v1.img.zst"),
        &"ab".repeat(32),
        "",
        Path::new("/cache/node.toml"),
        &boot(),
        &["/dev/sdb".to_string()],
        &Walls::of(labelled, claim, foreign, Vec::new()),
        "",
        &[],
        None,
        false,
        true,
    )
    .expect("a dry run");
    out.text()
}

fn free() -> Claimed<Server> {
    target::claimed_for_test(Server::dedicated("dc1", "2345004"), "203.0.113.13")
}

fn own() -> Claimed<Server> {
    target::claimed_own_for_test(Server::dedicated("dc1", "2345001"), "203.0.113.10")
}

/// `--keep-data` keeps the disks that carry the node's labels and `--wipe-labelled` formats them:
/// both is a command that contradicts itself, refused in words, never one of the two by luck of
/// the order the code reads them in.
#[test]
fn c2_4_c_the_flags_that_keep_and_wipe_labelled_disks_do_not_go_together() {
    assert_eq!(Labelled::of(false, false).unwrap(), Labelled::Stop);
    assert_eq!(Labelled::of(true, false).unwrap(), Labelled::Keep);
    assert_eq!(Labelled::of(false, true).unwrap(), Labelled::Wipe);
    let e = Labelled::of(true, true).expect_err("both");
    assert_eq!(out::kind_of(&e), out::REFUSED);
    let said = format!("{e:#}");
    assert!(
        said.contains("--keep-data")
            && said.contains("--wipe-labelled")
            && said.contains("not both"),
        "{said}"
    );
    assert_eq!(Labelled::wiping(true), Labelled::Wipe);
    assert_eq!(Labelled::wiping(false), Labelled::Stop);
}

/// The wall is lifted by the server a node of the command sits on, and only where the command did
/// not ask for something else: `Keep` keeps (the node's volumes are on those disks) and `Wipe`
/// wipes whatever the server is.
#[test]
fn c2_4_c_a_nodes_own_server_lifts_the_wall_and_changes_nothing_else() {
    assert_eq!(Labelled::Stop.on(&own()), Labelled::Wipe);
    assert_eq!(Labelled::Stop.on(&free()), Labelled::Stop);
    assert_eq!(Labelled::Keep.on(&own()), Labelled::Keep);
    assert_eq!(Labelled::Keep.on(&free()), Labelled::Keep);
    assert_eq!(Labelled::Wipe.on(&own()), Labelled::Wipe);
    assert_eq!(Labelled::Wipe.on(&free()), Labelled::Wipe);
}

/// Through `flash`, the one function that runs the script: the environment the rescue system is
/// handed carries `WIPE_LABELLED=1` for a node's own server and for `--wipe-labelled`, and not for
/// a server nobody sits on; `--keep-data` sets `KEEP_DATA=1` and never both. The old `flash` had
/// no such word, so a script that stops at labelled disks would have stopped a node's own re-flash.
#[test]
fn c2_4_c_flash_hands_the_script_wipe_labelled_only_when_the_server_may_lose_its_nodes_disks() {
    let said = dry_run(&free(), Labelled::Stop);
    assert!(said.contains("KEEP_DATA=0"), "{said}");
    assert!(!said.contains("WIPE_LABELLED"), "a free server: {said}");
    let said = dry_run(&own(), Labelled::Stop);
    assert!(
        said.contains("KEEP_DATA=0") && said.contains("WIPE_LABELLED=1"),
        "a node's own server: {said}"
    );
    let said = dry_run(&free(), Labelled::Wipe);
    assert!(said.contains("WIPE_LABELLED=1"), "asked for: {said}");
    let said = dry_run(&own(), Labelled::Keep);
    assert!(
        said.contains("KEEP_DATA=1") && !said.contains("WIPE_LABELLED"),
        "kept, not wiped: {said}"
    );
}

/// A replace carries the answer of its plan into the run (the old node's rows are gone by then, so
/// the run cannot see that the new server is the old node's own); a plan that does not say is an
/// error, never `false`.
#[test]
fn c2_4_c_a_plan_that_does_not_say_whether_labelled_disks_are_wiped_is_an_error_not_a_no() {
    let mut plan = Action::new("node provision", true, "a plan");
    let e = plan_wipes_labelled(&plan).expect_err("no answer in the plan");
    assert!(format!("{e:#}").contains("does not say"), "{e:#}");
    plan.details = json!({"server": {"wipe_labelled": true}});
    assert!(plan_wipes_labelled(&plan).unwrap());
    plan.details = json!({"server": {"wipe_labelled": false}});
    assert!(!plan_wipes_labelled(&plan).unwrap());
    plan.details = json!({"server": {"wipe_labelled": "yes"}});
    assert!(plan_wipes_labelled(&plan).is_err(), "a word is no bool");
}

// ---- X-DELTA-OPS-CMD-9: the walls are one value, built in one place -----------------------------

/// The label wall the script is run with is what the flags asked for, lifted only for the server a
/// node of the command sits on. `Labelled::Wipe` written into the walls (the label wall off for
/// every server) passed every test: the two call sites passed a `Labelled` of their own to `flash`
/// and no test ran them past the claim. Now `flash` takes the walls and the walls are made here.
#[test]
fn x_delta_ops_cmd_9_the_walls_carry_the_label_wall_the_flags_ask_for() {
    for (asked, on_free, on_own) in [
        (Labelled::Stop, Labelled::Stop, Labelled::Wipe),
        (Labelled::Keep, Labelled::Keep, Labelled::Keep),
        (Labelled::Wipe, Labelled::Wipe, Labelled::Wipe),
    ] {
        assert_eq!(
            Walls::of(asked, &free(), Vec::new(), Vec::new()).labelled(),
            on_free,
            "{asked:?} on a server nobody sits on"
        );
        assert_eq!(
            Walls::of(asked, &own(), Vec::new(), Vec::new()).labelled(),
            on_own,
            "{asked:?} on a node's own server"
        );
    }
    // and through `flash`: a free server under `Stop` is not told to wipe what carries a label
    let said = dry_run(&free(), Labelled::Stop);
    assert!(
        !said.contains("WIPE_LABELLED") && said.contains("KEEP_DATA=0"),
        "{said}"
    );
}

/// The serial wall reaches the script through `flash`, the one function that runs it: the serials
/// the walls carry are spelt into `FOREIGN_SERIALS` as `node|serial` pairs, a server that no other
/// node reported a disk for gets none, and the serial wall does not depend on the label wall (a
/// node's own server, whose label wall is lifted, still must not write another node's disk). An
/// `&[]` in place of the walls' serials passed every test.
#[test]
fn x_delta_ops_cmd_9_flash_hands_the_script_the_serials_of_the_other_nodes_disks() {
    let said = dry_run(&free(), Labelled::Stop);
    assert!(
        !said.contains("FOREIGN_SERIALS"),
        "no other node reported a disk: {said}"
    );
    let others = vec![
        ("n1".to_string(), "wd-wcc4n0000001".to_string()),
        ("n2".to_string(), "wd-wcc4n0000002".to_string()),
    ];
    let said = dry_run_with(&free(), Labelled::Stop, others.clone());
    assert!(
        said.contains("FOREIGN_SERIALS='n1|wd-wcc4n0000001 n2|wd-wcc4n0000002'"),
        "{said}"
    );
    let said = dry_run_with(&own(), Labelled::Stop, others);
    assert!(
        said.contains("FOREIGN_SERIALS='n1|wd-wcc4n0000001 n2|wd-wcc4n0000002'")
            && said.contains("WIPE_LABELLED=1"),
        "a node's own server: the label wall is lifted, the serial wall is not: {said}"
    );
}

/// What could not be compared is kept with the walls, in the words the comparison gave, for the run
/// to say (the plan says [`DISKS_COMPARED`], the run says what it could not do).
#[test]
fn x_delta_ops_cmd_9_the_walls_keep_what_could_not_be_compared() {
    let walls = Walls::of(
        Labelled::Stop,
        &free(),
        Vec::new(),
        vec!["this computer holds no inventory key".to_string()],
    );
    assert_eq!(walls.uncompared(), ["this computer holds no inventory key"]);
    assert!(walls.foreign().is_empty());
}
