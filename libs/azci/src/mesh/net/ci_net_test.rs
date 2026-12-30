use serde_json::json;

use super::*;
use crate::{
    mesh::net::{rights, scratch},
    refusal::Refusal,
    rights::OfMembers,
};

#[test]
fn a_pong_tells_what_a_machine_takes_and_an_older_one_takes_nothing() {
    let facts = facts_of(&json!({"t": "pong", "ci": pong_part(None, 4, 1)}));
    assert_eq!((facts.protocol, facts.slots, facts.closed.as_str()), (ci_ask::PROTOCOL, 4, ""));
    assert_eq!(facts.engine, crate::ci_cache::engine_mark());
    assert_eq!(facts_of(&json!({"ci": pong_part(None, 2, 2)})).closed, "it runs 2 jobs already");
    let old = facts_of(&json!({"t": "pong", "v": 1}));
    assert_eq!((old.protocol, old.slots), (0, 0));
    let odd = facts_of(&json!({"ci": {"v": 1, "slots": 100000, "load": -3.0}}));
    assert_eq!((odd.slots, odd.load), (crate::ci_box::MOST_SLOTS, 0.0));
}

#[test]
fn the_files_of_a_job_are_the_checkout_and_what_it_was_given() {
    let dir = super::super::scratch("cinet");
    let (src, given) = (dir.join("src"), dir.join("art"));
    std::fs::create_dir_all(src.join("a")).unwrap();
    std::fs::create_dir_all(given.join("out")).unwrap();
    std::fs::write(src.join("a/x"), "x").unwrap();
    std::fs::write(given.join("out/bin"), "bin").unwrap();
    let index = dir.join("index");
    write_index(crate::file_worker::Worker::locked(), &src, &["a/x".to_string()], &index).unwrap();
    let parts = Parts { src: src.clone(), index: index.clone(), given: vec![given.clone()] };
    let (manifest, paths) = files_of(&parts).unwrap();
    let names: Vec<&str> = manifest.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(names, ["a/x", ".azci-given/0/out/bin"]);
    assert!(manifest.entries.iter().all(|e| paths[&e.id].is_file()));
    assert!(files_of(&Parts { index: dir.join("none"), ..parts }).is_err(), "a list that is gone sends nothing");
}

/// The whole way of `azci run --native --node any`: what a machine says in its pong, its report, and the choice.
#[test]
fn a_member_that_takes_native_jobs_is_chosen_for_a_native_command() {
    let keep = scratch("cinet-native");
    let home = Home::at(keep.to_path_buf());
    let identity = keys::load_or_create(&home).unwrap();
    let owner = keys::create_owner(&home).unwrap();
    let _ = members::found(&home, &owner, &identity, "box", "home").unwrap();
    let me = identity.id_text();
    let seen = || {
        let member = Member::new("box");
        member.set(facts_of(&json!({"os": "linux", "arch": std::env::consts::ARCH, "cores": 8, "ci": pong_part(None, 4, 0), "rights": rights::pong_part(&home, &me)})));
        let report = member.report().unwrap();
        assert_eq!((report.state.clone(), report.native), (plan::State::Open, false), "a workflow job with native steps goes to no member");
        report
    };
    let kinds = crate::rights::kinds_of("make");
    let native = || {
        let report = seen();
        let takes = report.takes.takes_native(&kinds);
        plan::best(&plan::PlanJob::in_a_box("make", plan::this_arch()), &[crate::for_the_command(report, takes, true)])
    };
    let refused = |why: Refusal| assert_eq!(native().unwrap_err(), [format!("box: {why}")]);

    // nobody said yes, then only the owner of the network
    refused(Refusal::NativeOff { settings: 0 });
    let _ = rights::commit(&home, &owner, rights::Part::Machines, |record| {
        record.set_native(&me, true);
        Ok(())
    })
    .unwrap();
    refused(Refusal::NativeNotHere);
    // and the person at the machine
    rights::set_native_of_members(&home, OfMembers::Taken).unwrap();
    assert_eq!(native().map(|(at, _)| at), Ok(0));

    // a command for WASM makes no machine of native steps out of it, and a machine that is full says so
    let report = seen();
    let takes = report.takes.takes(&kinds);
    assert!(!crate::for_the_command(report.clone(), takes, false).native);
    let full = plan::NodeReport { full: "it runs 9 commands already".to_string(), ..report };
    let takes = full.takes.takes_native(&kinds);
    assert_eq!(crate::for_the_command(full, takes, true).state, plan::State::Refuses("it runs 9 commands already".to_string()));
}
