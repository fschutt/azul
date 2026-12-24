use super::*;

#[test]
fn an_app_takes_the_calls_of_the_runner_and_opens_its_doors_only() {
    let listens = Listens { port: 20_005, from: 30_208..=30_719 };
    assert_eq!(
        rules(Some(&listens), &[20_001, 20_002]),
        "dns:allow=localhost:0,ipv4:allow=*:20005/in,ipv6:allow=*:20005/in,ipv4:allow=127.0.0.1:30208-30719/out,ipv6:allow=[::ffff:127.0.0.1]:30208-30719/out,ipv4:allow=127.0.0.1:20001/out,ipv6:allow=[::ffff:127.0.0.1]:20001/out,ipv4:allow=127.0.0.1:20002/out,ipv6:allow=[::ffff:127.0.0.1]:20002/out"
    );
}

/// An empty list would be no rule at all on a line that somebody shortens; this one names a port that no connection leads to.
#[test]
fn a_job_without_a_door_connects_to_nothing() {
    assert_eq!(rules(None, &[]), "dns:allow=localhost:0");
}
