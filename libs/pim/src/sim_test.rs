//! Runs at random that can be repeated: their numbers, their seeds, and how one that ends wrong is told.

pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    pub(crate) fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

/// The seeds of the runs at random. `AZ_PIM_RUNS`: how many (a change of the merge wants two thousand once),
/// `AZ_PIM_FIRST`: the first of them. A seed always gives the same run.
pub(crate) fn runs() -> Vec<u64> {
    let number = |name: &str| std::env::var(name).ok().and_then(|n| n.parse::<u64>().ok());
    let first = number("AZ_PIM_FIRST").unwrap_or(1);
    (first..first + number("AZ_PIM_RUNS").unwrap_or(24)).collect()
}

/// Every run that ends wrong is named with its seed, and the shortest one told with every step of it. `run` gives the
/// number of its steps, what is wrong, and the steps.
pub(crate) fn all_end_well(run: impl Fn(u64) -> Result<(), (u32, String, String)>) {
    let seeds = runs();
    let mut bad: Vec<(u32, u64, String, String)> = seeds
        .iter()
        .filter_map(|seed| run(*seed).err().map(|(steps, why, log)| (steps, *seed, why, log)))
        .collect();
    bad.sort();
    let named: Vec<String> = bad.iter().map(|(steps, seed, why, _)| format!("seed {seed}, {steps} steps: {why}")).collect();
    let log = bad.first().map_or("", |(_, _, _, log)| log);
    assert!(bad.is_empty(), "{} of {} end wrong\n{}\n{log}", bad.len(), seeds.len(), named.join("\n"));
}
