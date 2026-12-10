//! Temporary debug runs (not for landing).
use azlin_sim::step::Step;
use azlin_sim::{directed_named, run_directed, Scenario, Stage, Verdict};

fn replay(seed: u64, lines: &[&str]) {
    let steps: Vec<Step> = lines
        .iter()
        .map(|l| Step::parse(l).unwrap_or_else(|e| panic!("{l}: {e:?}")))
        .collect();
    let outcome = Scenario::standard(seed, Stage::S1).replay(&steps);
    match &outcome.verdict {
        Verdict::Red(f) => eprintln!("DBG seed{seed} red {} at {}: {}", f.invariant.name(), f.at_step, f.message),
        Verdict::Green => eprintln!("DBG seed{seed} green"),
    }
}

#[test]
fn zz_late_record() {
    let d = directed_named("restore_late_record_keeps_progress").expect("directed");
    let outcome = run_directed(d).expect("built");
    eprintln!("DBG late verdict green: {:?}", matches!(outcome.verdict, Verdict::Green));
}

#[test]
fn zz_seed3() {
    replay(
        3,
        &[
            "offsite salt=0xdc9a2ad9",
            "append dev=0x01 chain=0xf3 payload=0x4790 salt=0x9b359af4",
            "quiesce salt=0x48a925d3",
            "offsite salt=0xb4b5779c",
            "disaster copy=0x42 sig=map announce=1 salt=0x6f3d3a78",
            "poll node=0x00 n=0x03 salt=0xe06c9945",
            "poll node=0x00 n=0x03 salt=0x2ff3b79c",
            "disaster copy=0x9b sig=map announce=1 salt=0xe6630fbe",
            "tick secs=0x00000001 salt=0xa8622623",
            "quiesce salt=0x02f0e225",
        ],
    );
}

#[test]
fn zz_seed11() {
    replay(
        11,
        &[
            "head_tick salt=0xdcb0e420",
            "append dev=0x00 chain=0x2d payload=0x2a8a salt=0x71ceb770",
            "append dev=0x00 chain=0xc9 payload=0x5197 salt=0x31e3e745",
            "offsite salt=0x9572c628",
            "tick secs=0x00000004 salt=0x8d6da04f",
            "deliver n=0x03 salt=0x16110d59",
            "checkpoint chain=0xd0 salt=0xd56bb07d",
            "offsite salt=0xc746ec2c",
            "disaster copy=0x9c sig=map announce=1 salt=0x4c71deec",
            "poll node=0x00 n=0x02 salt=0x7d43b6eb",
            "fetch dev=0x01 chain=0xd3 salt=0xc14c4638",
            "deliver n=0x04 salt=0x951ed738",
            "tick secs=0x00000001 salt=0xdd12fab1",
            "quiesce salt=0xbf8c11df",
        ],
    );
}

#[test]
fn zz_seed22() {
    replay(
        22,
        &[
            "offsite salt=0xd2bc4c38",
            "append dev=0x05 chain=0x4b payload=0x0460 salt=0xdf714911",
            "append dev=0x05 chain=0xc0 payload=0x1d59 salt=0xa87156c9",
            "append dev=0x05 chain=0x9b payload=0xad79 salt=0xc3a69327",
            "append dev=0x04 chain=0x9b payload=0xe0d4 salt=0x33142c85",
            "append dev=0x01 chain=0xd6 payload=0xb35c salt=0x63071279",
            "quiesce salt=0x52ea4166",
            "append dev=0x04 chain=0x78 payload=0xaa44 salt=0xf0ee8a0a",
            "disaster copy=0xb5 sig=map announce=1 salt=0xbc082ccc",
            "append dev=0x00 chain=0xb7 payload=0x287f salt=0xeea5b617",
            "append dev=0x05 chain=0xae payload=0xe7b1 salt=0x28df1539",
            "quiesce salt=0x3d54c19c",
            "disaster copy=0x2b sig=map announce=1 salt=0x9a6a1b35",
            "quiesce salt=0xf731705b",
        ],
    );
}

#[test]
fn zz_seed7() {
    replay(
        7,
        &[
            "offsite salt=0x30d5f80c",
            "append dev=0x02 chain=0x28 payload=0x1fec salt=0xdb0ee469",
            "append dev=0x03 chain=0xf0 payload=0xf35d salt=0xbee5db1a",
            "quiesce salt=0x20b2d1b6",
            "append dev=0x03 chain=0x34 payload=0x9623 salt=0x514007f9",
            "append dev=0x03 chain=0x1f payload=0x0b33 salt=0xfdc5a4ec",
            "disaster copy=0x58 sig=map announce=1 salt=0x15e4d081",
            "append dev=0x01 chain=0x75 payload=0x758f salt=0x2bd311b7",
            "quiesce salt=0x96188d96",
            "append dev=0x02 chain=0x64 payload=0x1846 salt=0x2f62e188",
            "offsite salt=0xabbda0ed",
            "offsite salt=0x52681dd8",
            "disaster copy=0x93 sig=map announce=1 salt=0xb5581111",
            "append dev=0x00 chain=0x06 payload=0xb09d salt=0xec070beb",
            "quiesce salt=0x5d0be845",
        ],
    );
}

mod s109 {
    use azlin_seams::sim::Rng;
    use azlin_sim::draw::below;
    use azlin_sim::{small_world, DiskFault, Profile, Scenario, SigChoice, Steps, Verdict};

    fn schedule(seed: u64, lying: bool) -> Vec<azlin_sim::Step> {
        let mut rng = Rng::new(0x5_1_09 + seed);
        let mut steps = Steps::with_salt(seed as u32);
        for _ in 0..50 {
            match below(&mut rng, 14) {
                0 | 1 | 2 => {
                    steps = steps.append(
                        below(&mut rng, 2) as u8,
                        below(&mut rng, 2) as u8,
                        below(&mut rng, 500) as u16,
                    )
                }
                3 | 4 => steps = steps.poll(below(&mut rng, 3) as u8, 1 + below(&mut rng, 4) as u8),
                5 => steps = steps.tick(1 + below(&mut rng, 6) as u32),
                6 | 7 => steps = steps.deliver(1 + below(&mut rng, 4) as u8),
                8 => steps = steps.crash(0),
                9 => steps = steps.restart(0, false),
                10 => steps = steps.head_tick(),
                11 => steps = steps.offsite(),
                12 if lying => steps = steps.disk(0, DiskFault::Lie),
                12 => steps = steps.poll(0, 6),
                _ => steps = steps.disaster(below(&mut rng, 4) as u8, SigChoice::Map, true),
            }
        }
        steps.quiesce().build()
    }

    fn one(seed: u64, lying: bool) {
        let config = small_world().with_profile(Profile::Calm);
        let scenario = Scenario::new(0x5_1_09 + seed, config).expect("valid");
        let outcome = scenario.replay(&schedule(seed, lying));
        if let Verdict::Red(f) = &outcome.verdict {
            eprintln!("DBG s109 seed {seed} lying {lying} red {} at {}: {}", f.invariant.name(), f.at_step, f.message);
        } else {
            eprintln!("DBG s109 seed {seed} lying {lying} green");
        }
    }

    #[test]
    fn zz_s109_seed9() {
        one(9, false);
    }

    #[test]
    fn zz_s109_seed40() {
        one(40, false);
    }

    #[test]
    fn zz_s109_seed52() {
        one(52, true);
    }

    #[test]
    fn zz_survey_s109() {
        for lying in [false, true] {
            for seed in 0..300u64 {
                let config = small_world().with_profile(Profile::Calm);
                let scenario = Scenario::new(0x5_1_09 + seed, config).expect("valid");
                let outcome = scenario.replay(&schedule(seed, lying));
                if let Verdict::Red(f) = &outcome.verdict {
                    println!(
                        "SURVEY s109 lying {lying} seed {seed}: {} at {}: {}",
                        f.invariant.name(),
                        f.at_step,
                        f.message.chars().take(160).collect::<String>()
                    );
                }
            }
        }
        println!("SURVEY s109 done");
    }
}

#[test]
fn zz_survey_fast() {
    use azlin_sim::{run_seeds, MemSeeds, RunOptions};
    let mut opts = RunOptions::fast();
    opts.max_failures = 1000;
    opts.shrink = true;
    let mut store = MemSeeds::new();
    let report = run_seeds(&opts, &mut store);
    println!("SURVEY fast seeds {} steps {}", report.seeds, report.steps);
    for (label, list) in [("failure", &report.failures), ("known_gap", &report.known_gaps), ("harness", &report.harness)] {
        for f in list {
            println!(
                "SURVEY fast {label} seed {} {} at {}: {}",
                f.seed,
                f.failure.invariant.name(),
                f.failure.at_step,
                f.failure.message.chars().take(160).collect::<String>()
            );
            if f.steps.len() <= 40 {
                for step in &f.steps {
                    println!("SURVEY   step {}", step.to_line());
                }
                let text = azlin_sim::SeedFile {
                    name: format!("zz-{}", f.seed),
                    stage: opts.stage,
                    seed: f.seed,
                    config: f.config.clone(),
                    invariant: f.failure.invariant,
                    expect: azlin_sim::Expect::Fails,
                    note: String::from("survey"),
                    steps: f.steps.clone(),
                }
                .to_text();
                for line in text.lines() {
                    println!("SEEDFILE seed={} {}", f.seed, line);
                }
            } else {
                println!("SURVEY   {} steps", f.steps.len());
            }
        }
    }
    println!("SURVEY fast done");
}

#[test]
fn zz_late_after() {
    use azlin_sim::{small_world, Defect, DIRECTED_SEED};
    let d = directed_named("restore_late_record_after_progress").expect("directed");
    let honest = run_directed(d).expect("built");
    match &honest.verdict {
        Verdict::Green => eprintln!("DBG late-after honest green"),
        Verdict::Red(f) => eprintln!("DBG late-after honest RED {} at {}: {}\n{}\n{}", f.invariant.name(), f.at_step, f.message, f.trace_tail.join("\n"), f.state.join("\n")),
    }
    let scenario = Scenario::new(DIRECTED_SEED, small_world()).expect("valid").with_defect(Defect::LateRecordRebuildsAll);
    let out = scenario.replay(&(d.steps)());
    match &out.verdict {
        Verdict::Green => eprintln!("DBG late-after plant GREEN\n{}\n{}", out.trace_tail.join("\n"), out.state.join("\n")),
        Verdict::Red(f) => eprintln!("DBG late-after plant red {} at {}: {}", f.invariant.name(), f.at_step, f.message),
    }
}

#[test]
fn zz_replay_file() {
    let Ok(path) = std::env::var("ZZ_SEED_FILE") else {
        return;
    };
    let text = std::fs::read_to_string(&path).expect("readable");
    let file = azlin_sim::SeedFile::parse(&text).expect("parses");
    let scenario = Scenario::new(file.seed, file.config.clone()).expect("valid");
    let outcome = scenario.replay(&file.steps);
    match &outcome.verdict {
        Verdict::Red(f) => eprintln!(
            "DBG file {path} red {} at {}: {}\n{}\n{}",
            f.invariant.name(),
            f.at_step,
            f.message,
            f.trace_tail.join("\n"),
            f.state.join("\n")
        ),
        Verdict::Green => eprintln!("DBG file {path} green"),
    }
}

#[test]
fn zz_cov_fast() {
    use azlin_sim::sched::JobKind;
    use azlin_sim::{crash_cases, run_directed, run_seeds, Coverage, FaultKind, MemSeeds, RunOptions, Scenario, DIRECTED, DIRECTED_SEED};
    let opts = RunOptions::fast();
    let mut store = MemSeeds::new();
    let report = run_seeds(&opts, &mut store);
    let seed_cov = report.coverage.clone();
    println!("COV steps {} skipped {}", seed_cov.steps, seed_cov.skipped);
    for (kind, n) in &seed_cov.skips {
        println!("COV skip {:?} {}", kind, n);
    }
    let mut all = seed_cov.clone();
    for d in DIRECTED {
        if let Some(o) = run_directed(d) {
            all.merge(&o.coverage);
        }
    }
    for case in crash_cases() {
        let Ok(s) = Scenario::new(DIRECTED_SEED, azlin_sim::small_world()) else { continue };
        let o = s.replay(&case.steps);
        all.merge(&o.coverage);
    }
    for kind in FaultKind::ALL {
        println!("COV fault {} {}", kind.name(), all.fault(kind));
    }
    for kind in JobKind::ALL {
        for phase in 1..=kind.phases() {
            let c = all.crash_points.get(&(kind, phase)).copied().unwrap_or(0);
            println!("COV crash {} after {} {}", kind.handler().name, phase, c);
        }
    }
    for kind in azlin_sim::AttackKind::ALL {
        let t = all.attacks.get(&kind).copied().unwrap_or_default();
        println!("COV attack {} attempted {} met {}", kind.name(), t.attempted, t.met);
    }
    let _: Coverage = all;
}

mod common;

#[test]
fn zz_plants() {
    use azlin_sim::{shrink, Verdict};
    for plant in common::planted().iter().filter(|p| p.variants == 1).take(12) {
        match plant.run() {
            None => println!("PLANT {} NEVER RED\n{}", plant.invariant.name(), plant.diagnose().lines().take(40).collect::<Vec<_>>().join("\n")),
            Some((_, scenario, outcome)) => {
                let Verdict::Red(failure) = &outcome.verdict else { continue };
                let steps = shrink(&scenario, outcome.steps.clone(), failure);
                println!("PLANT {} shrunk to {}", plant.invariant.name(), steps.len());
                if steps.len() > 10 {
                    for s in &steps {
                        println!("PLANT   {}", s.to_line());
                    }
                }
            }
        }
    }
}

#[test]
fn zz_x06() {
    use azlin_sim::{Config, Defect, Stage, Steps, Verdict, AttackKind};
    let config = Config::standard(0, Stage::S1).with_steps(1);
    let scenario = Scenario::new(0, config).expect("cfg").with_defect(Defect::DeviceAdmitsUnchecked);
    let steps = Steps::new().append(0, 0, 1).append(1, 0, 2).quiesce().attack(AttackKind::WrongChainEntry, 0, 0).tick(3).quiesce().build();
    let outcome = scenario.replay(&steps);
    match &outcome.verdict {
        Verdict::Green => println!("X06 green"),
        Verdict::Red(f) => println!("X06 red {} {}", f.invariant.name(), f.message),
    }
    for line in outcome.trace_tail.iter().take(60) {
        println!("X06 {line}");
    }
}

#[test]
fn zz_minimal_late() {
    use azlin_sim::{shrink, Defect, Verdict};
    let d = directed_named("restore_late_record_after_progress").expect("directed");
    let base = (d.steps)();
    for (label, n, tick) in [("n255", 255u8, 0u32), ("n255 tick60", 255, 60), ("n255 tick300", 255, 300), ("n12 tick60", 12, 60), ("n255 tick10", 255, 10)] {
        let steps: Vec<Step> = base
            .iter()
            .map(|s| match *s {
                Step::Poll { node, salt, .. } => Step::Poll { node, n, salt },
                Step::Deliver { salt, .. } => Step::Deliver { n, salt },
                Step::Tick { salt, .. } if tick > 0 => Step::Tick { secs: tick, salt },
                other => other,
            })
            .collect();
        let sc = Scenario::new(azlin_sim::DIRECTED_SEED, azlin_sim::small_world()).expect("cfg").with_defect(Defect::LateRecordRebuildsAll);
        let honest = Scenario::new(azlin_sim::DIRECTED_SEED, azlin_sim::small_world()).expect("cfg");
        let outcome = sc.replay(&steps);
        let h = honest.replay(&steps);
        match (&outcome.verdict, &h.verdict) {
            (Verdict::Red(f), Verdict::Green) => {
                let shrunk = shrink(&sc, outcome.steps.clone(), f);
                let honest_shrunk = matches!(honest.replay(&shrunk).verdict, Verdict::Green);
                println!("MIN {label}: red {} shrunk to {} honest-green {}", f.invariant.name(), shrunk.len(), honest_shrunk);
                if shrunk.len() <= 12 {
                    for s in &shrunk {
                        println!("MIN   {}", s.to_line());
                    }
                }
            }
            (a, b) => println!("MIN {label}: plant {} honest {}", matches!(a, Verdict::Red(_)), matches!(b, Verdict::Red(_))),
        }
    }
}

#[test]
fn zz_crash_cases() {
    use azlin_sim::sched::JobKind;
    use azlin_sim::{crash_cases, Steps, DIRECTED_SEED};
    let sc = || Scenario::new(DIRECTED_SEED, azlin_sim::small_world()).expect("cfg");
    for case in crash_cases() {
        let o = sc().replay(&case.steps);
        let n = o.coverage.crash_points.get(&(case.kind, case.phase)).copied().unwrap_or(0);
        let red = match &o.verdict { Verdict::Red(f) => f.invariant.name(), Verdict::Green => "green" };
        println!("CASE {} after {}: {} ({})", case.kind.handler().name, case.phase, n, red);
    }
    let base = || Steps::new().append(0, 0, 1).append(1, 1, 2).quiesce().offsite().quiesce();
    let count = |steps: Vec<Step>, kind: JobKind, phase: u8| {
        let mut all = Vec::new();
        for _ in 0..3 {
            all.extend(steps.clone());
        }
        let o = sc().replay(&all);
        (o.coverage.crash_points.get(&(kind, phase)).copied().unwrap_or(0), match &o.verdict { Verdict::Red(f) => f.invariant.name(), Verdict::Green => "green" })
    };
    // L.fetch after 3
    for pause in [0u32, 25, 30, 60] {
        let steps = base().tick(pause).fetch(0, 0).tick(3).deliver(1).polls(0, 2).crash(0).restart(0, false).quiesce().build();
        println!("TRY fetch pause {pause}: {:?}", count(steps, JobKind::LFetch, 3));
    }
    // D.propose after 4
    for (d1, d2, p) in [(1u8, 1u8, 2u8), (12, 12, 2), (1, 12, 2), (12, 1, 2), (12, 12, 3), (12, 12, 4)] {
        let steps = base().append(0, 0, 7).poll(1, 1).tick(3).deliver(d1).poll(0, 5).tick(3).deliver(d2).poll(1, p).crash(1).restart(1, false).quiesce().build();
        println!("TRY propose d1 {d1} d2 {d2} polls {p}: {:?}", count(steps, JobKind::DPropose, 4));
    }
}

#[test]
fn zz_search_late() {
    use azlin_sim::{shrink, Defect, Verdict, DIRECTED_SEED};
    let plant = Scenario::new(DIRECTED_SEED, azlin_sim::small_world()).expect("cfg").with_defect(Defect::LateRecordRebuildsAll);
    let honest = Scenario::new(DIRECTED_SEED, azlin_sim::small_world()).expect("cfg");
    let text = "offsite salt=0xdaa66d13\ncrash node=0x02 salt=0x78dde6c4\nappend dev=0x00 chain=0x00 payload=0x0002 salt=0x17156075\ndisaster copy=0x00 sig=map announce=1 salt=0x6df7ddce\npoll node=0x00 n=0x04 salt=0x0c2f577f\ntick secs=0x0000003c salt=0xaa66d130\ndeliver n=0x0c salt=0x489e4ae1\nrestart node=0x02 disk=keep salt=0xe6d5c492\npoll node=0x00 n=0x0c salt=0x850d3e43\ntick secs=0x00000003 salt=0x5fb3ab56\ndeliver n=0x0c salt=0xfdeb2507\npoll node=0x00 n=0x0c salt=0xca4d5fa2\ntick secs=0x00000003 salt=0xa4f3ccb5\ndeliver n=0x0c salt=0x432b4666\npoll node=0x02 n=0x0c salt=0x1dd1b379";
    let start: Vec<Step> = text.lines().map(|l| Step::parse(l).expect("parse")).collect();
    let mut state = 0x9e3779b97f4a7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut best: Vec<Step> = start.clone();
    let mut tried = 0u32;
    for round in 0..4000u32 {
        let mut cand = best.clone();
        // Perturb: change values, drop a step, or insert one.
        for _ in 0..(1 + next() % 3) {
            let len = cand.len().max(1);
            let at = (next() as usize) % len;
            let salt = next() as u32;
            match next() % 8 {
                0 => {
                    if let Some(Step::Tick { salt, .. }) = cand.get(at).copied() {
                        let secs = [1u32, 3, 30, 60, 300][(next() % 5) as usize];
                        cand[at] = Step::Tick { secs, salt };
                    }
                }
                1 => {
                    if let Some(Step::Poll { node, salt, .. }) = cand.get(at).copied() {
                        cand[at] = Step::Poll { node, n: [1u8, 4, 12, 255][(next() % 4) as usize], salt };
                    }
                }
                2 => {
                    if let Some(Step::Deliver { salt, .. }) = cand.get(at).copied() {
                        cand[at] = Step::Deliver { n: [1u8, 12, 255][(next() % 3) as usize], salt };
                    }
                }
                3 => {
                    let step = match next() % 6 {
                        0 => Step::HeadTick { salt },
                        1 => Step::Fetch { dev: (next() % 2) as u8, chain: (next() % 2) as u8, salt },
                        2 => Step::Resend { dev: (next() % 2) as u8, salt },
                        3 => Step::Poll { node: (next() % 3) as u8, n: 255, salt },
                        4 => Step::Deliver { n: 255, salt },
                        _ => Step::Tick { secs: [1u32, 3, 30, 60][(next() % 4) as usize], salt },
                    };
                    cand.insert(at, step);
                }
                4 => {
                    if cand.len() > 6 {
                        cand.remove(at);
                    }
                }
                5 => {
                    let other = (next() as usize) % len;
                    cand.swap(at, other);
                }
                _ => {
                    if let Some(Step::Append { dev, chain, payload, .. }) = cand.get(at).copied() {
                        cand[at] = Step::Append { dev: (next() % 2) as u8 ^ dev, chain, payload, salt };
                    }
                }
            }
        }
        tried += 1;
        let outcome = plant.replay(&cand);
        let Verdict::Red(f) = &outcome.verdict else { continue };
        if f.invariant.name() != "inv_restore_a_late_record_keeps_progress" {
            continue;
        }
        if !matches!(honest.replay(&cand).verdict, Verdict::Green) {
            continue;
        }
        let shrunk = shrink(&plant, outcome.steps.clone(), f);
        if shrunk.len() < best.len() && matches!(honest.replay(&shrunk).verdict, Verdict::Green) {
            println!("MIN2 round {round}: {} steps", shrunk.len());
            best = shrunk;
        }
    }
    println!("MIN2 tried {tried}, best {} steps", best.len());
    for s in &best {
        println!("MIN2   {}", s.to_line());
    }
}
