//! The splitter: each line of a file is a step, the steps run as parallel jobs.

use crate::clock::seconds;
use crate::job::Code;

/// One command per line; blank lines and `#` comments are not steps.
pub fn parse_steps(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

/// How a step ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    /// `None`: the job could not be started.
    pub job: Option<Code>,
    pub passed: bool,
    /// How long the command ran.
    pub millis: u64,
    pub ending: String,
}

/// What the splitter needs of the job runner.
pub trait Jobs {
    fn start(&mut self, command: &str) -> Result<Code, String>;
    /// `None` while the job runs.
    fn poll(&mut self, job: Code) -> Option<Outcome>;
    fn pause(&mut self);
}

/// Runs every step, at most `at_once` together. `done` hears of each step as it ends; the
/// result is in the order of the steps.
pub fn schedule<J: Jobs>(
    jobs: &mut J,
    steps: &[String],
    at_once: usize,
    mut done: impl FnMut(usize, &Outcome),
) -> Vec<Outcome> {
    let mut outcomes: Vec<Option<Outcome>> = vec![None; steps.len()];
    let mut running: Vec<(usize, Code)> = Vec::new();
    let mut next = 0;
    while next < steps.len() || !running.is_empty() {
        while running.len() < at_once.max(1) && next < steps.len() {
            match jobs.start(&steps[next]) {
                Ok(job) => running.push((next, job)),
                Err(why) => {
                    let outcome = Outcome { job: None, passed: false, millis: 0, ending: why };
                    done(next, &outcome);
                    outcomes[next] = Some(outcome);
                }
            }
            next += 1;
        }
        let before = running.len();
        running.retain(|&(step, job)| match jobs.poll(job) {
            Some(outcome) => {
                done(step, &outcome);
                outcomes[step] = Some(outcome);
                false
            }
            None => true,
        });
        if running.len() == before && !running.is_empty() {
            jobs.pause();
        }
    }
    outcomes.into_iter().flatten().collect()
}

/// The table of the steps, the wall time and the speed-up.
pub fn report(steps: &[String], outcomes: &[Outcome], wall_ms: u64, at_once: usize) -> String {
    let mut text = String::from("\nstep      time  job           result              command\n");
    for (index, (step, outcome)) in steps.iter().zip(outcomes).enumerate() {
        let job = outcome.job.map_or("-".to_string(), |j| j.to_string());
        text += &format!(
            "{:>4}  {:>8}  {job:<12}  {:<18}  {step}\n",
            index + 1,
            seconds(outcome.millis),
            outcome.ending
        );
    }
    let failed = outcomes.iter().filter(|o| !o.passed).count();
    let one_by_one: u64 = outcomes.iter().map(|o| o.millis).sum();
    text += &format!(
        "\n{} steps, {} passed, {failed} failed, at most {at_once} at a time\n\
         wall time    {}\n\
         one by one   {}  (the step times added up)\n\
         speed-up     {:.1}x\n",
        outcomes.len(),
        outcomes.len() - failed,
        seconds(wall_ms),
        seconds(one_by_one),
        one_by_one as f64 / wall_ms.max(1) as f64
    );
    text
}

#[cfg(test)]
#[path = "split_test.rs"]
mod tests;
