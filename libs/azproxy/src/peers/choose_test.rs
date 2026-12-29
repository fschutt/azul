use super::*;

fn local(running: u32) -> Offer {
    Offer { local: true, fit: Fit::Same, doubtful: false, knows: false, running, places: 4, all_running: running, cores: 4 }
}

fn peer(running: u32) -> Offer {
    Offer { local: false, ..local(running) }
}

#[test]
fn the_choice_by_table() {
    let other = |offer: Offer| Offer { fit: Fit::Other, ..offer };
    let doubtful = |offer: Offer| Offer { doubtful: true, ..offer };
    let knows = |offer: Offer| Offer { knows: true, ..offer };
    let rows: [(&str, Vec<Offer>, Vec<usize>); 17] = [
        ("nobody can", vec![], vec![]),
        ("alone", vec![local(9)], vec![0]),
        ("both free: stay", vec![local(0), peer(0)], vec![0, 1]),
        ("three of four places taken: stay", vec![local(3), peer(0)], vec![0, 1]),
        ("full here, free there: pass", vec![local(4), peer(0)], vec![1, 0]),
        ("full on both: stay", vec![local(4), peer(4)], vec![0, 1]),
        ("a queue here, one request less there is no reason", vec![local(8), peer(8)], vec![0, 1]),
        ("a long queue here, a short one there: pass", vec![local(8), peer(5)], vec![1, 0]),
        ("no app here: pass, however busy the other is", vec![peer(40)], vec![0]),
        ("the least loaded of two", vec![local(6), peer(3), peer(1)], vec![2, 1, 0]),
        ("another version only when nobody has this one", vec![other(peer(0)), peer(9)], vec![1, 0]),
        ("one that missed an answer gets nothing while this one can, however full", vec![local(9), doubtful(peer(0))], vec![0, 1]),
        ("and nothing while a third can", vec![doubtful(peer(0)), peer(9)], vec![1, 0]),
        ("it is asked when nobody else has the version", vec![doubtful(peer(0)), other(peer(0))], vec![0, 1]),
        ("a visitor whom the app knows there goes there, however busy it is", vec![local(0), peer(1), knows(peer(9))], vec![2, 0, 1]),
        ("and stays here when it is here", vec![knows(local(9)), peer(0)], vec![0, 1]),
        ("but waits for no server that missed an answer", vec![local(0), knows(doubtful(peer(0)))], vec![0, 1]),
    ];
    for (name, offers, wanted) in rows {
        assert_eq!(order(&offers, 0), wanted, "{name}");
    }
}

#[test]
fn servers_of_the_same_load_take_turns() {
    let offers = [local(20), peer(1), peer(1), peer(1)];
    let first: Vec<usize> = (0..4).map(|turn| order(&offers, turn)[0]).collect();
    let mut seen = first.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen, [1, 2, 3], "{first:?}");
}

#[test]
fn the_cores_of_the_machine_and_the_other_sites_count() {
    assert_eq!(Offer { places: 32, ..local(3) }.load(), 1000, "32 places on 4 cores are 4");
    assert_eq!(Offer { places: 1, ..local(0) }.load(), 1000);
    assert_eq!(Offer { all_running: 7, ..local(0) }.load(), 2000, "other sites keep the machine busy");
    assert_eq!(Offer { places: 0, cores: 0, ..local(0) }.load(), 1000, "a server that says nothing sensible has one place");
}

#[test]
fn a_busy_machine_passes_on_a_site_that_is_quiet() {
    assert_eq!(order(&[Offer { all_running: 12, ..local(0) }, peer(0)], 0), [1, 0]);
}
