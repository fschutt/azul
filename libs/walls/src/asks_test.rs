use azlin_syscalls::{Internet, Local, Sockets};

use super::*;

static MACHINES: [Machine; 2] = [Machine::X86_64, Machine::Arm64];

#[test]
fn a_filter_answers_as_its_list_says() {
    for machine in MACHINES {
        let engine = Asks::of(Who::Engine, machine);
        assert_eq!(engine.call("read", [0; 6]), Meets::Open);
        assert_eq!(engine.call("socket", [1, 1, 0, 0, 0, 0]), Meets::Refusal);
        assert_eq!(engine.call("socket", [2, 1, 0, 0, 0, 0]), Meets::Open);
        assert_eq!(engine.call("mount", [0; 6]), Meets::Refusal);
        assert_eq!(engine.call("no such call", [0; 6]), Meets::Refusal);
    }
}

#[test]
fn the_engine_of_a_step_connects_through_the_watch() {
    for machine in MACHINES {
        let asks = Asks::of(Who::CiEngine(Sockets { local: Local::Closed, internet: Internet::Tcp }), machine);
        assert_eq!(asks.call("connect", [0; 6]), Meets::TheWatch);
        assert_eq!(asks.call("bind", [0; 6]), Meets::TheWatch);
        assert_eq!(asks.call("socket", [2, 2, 0, 0, 0, 0]), Meets::Refusal);
    }
}

#[test]
fn a_filter_that_nobody_can_follow_counts_as_open() {
    let odd = |code, k| Asks { filter: vec![Step { code, yes: 0, no: 0, k }], machine: Machine::X86_64 };
    assert_eq!(odd(0x99, 0).call("read", [0; 6]), Meets::Open);
    assert_eq!(odd(0x20, 5).call("read", [0; 6]), Meets::Open);
    assert_eq!(Asks { filter: Vec::new(), machine: Machine::X86_64 }.call("read", [0; 6]), Meets::Open);
}
