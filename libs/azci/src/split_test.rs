use super::*;

/// Jobs that take as many pauses as their command says; `refuse` does not start.
#[derive(Default)]
struct Fake {
    /// (pauses left, command) of every job, the job number is the index
    jobs: Vec<(u32, String)>,
    running: usize,
    most_at_once: usize,
}

impl Jobs for Fake {
    fn start(&mut self, command: &str) -> Result<Code, String> {
        let ticks = command.parse().map_err(|_| "refused".to_string())?;
        self.jobs.push((ticks, command.to_string()));
        self.running += 1;
        self.most_at_once = self.most_at_once.max(self.running);
        Ok(Code::from_value(self.jobs.len() as u64 - 1).unwrap())
    }

    fn poll(&mut self, job: Code) -> Option<Outcome> {
        let (left, command) = &self.jobs[job.value() as usize];
        if *left > 0 {
            return None;
        }
        let millis = command.parse::<u64>().unwrap() * 1000;
        self.running -= 1;
        Some(Outcome { job: Some(job), passed: true, millis, ending: "passed".to_string() })
    }

    fn pause(&mut self) {
        for (left, _) in &mut self.jobs {
            *left = left.saturating_sub(1);
        }
    }
}

fn steps(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn blank_lines_and_comments_are_not_steps() {
    assert_eq!(
        parse_steps("# build\n\n  cargo build  \r\ncargo test # all\n"),
        ["cargo build", "cargo test # all"]
    );
}

#[test]
fn every_step_runs_and_no_more_than_the_limit_together() {
    let mut fake = Fake::default();
    let list = steps(&["5", "1", "1", "1", "2"]);
    let mut ended = Vec::new();
    let outcomes = schedule(&mut fake, &list, 2, |step, _| ended.push(step));
    assert_eq!(fake.most_at_once, 2);
    assert_eq!(fake.jobs.len(), 5);
    // the long first step ends after the short ones that ran beside it
    assert_eq!(ended[0], 1);
    let times: Vec<u64> = outcomes.iter().map(|o| o.millis).collect();
    assert_eq!(times, [5000, 1000, 1000, 1000, 2000]);
}

#[test]
fn a_step_that_does_not_start_counts_as_failed() {
    let list = steps(&["1", "refuse", "1"]);
    let outcomes = schedule(&mut Fake::default(), &list, 1, |_, _| {});
    assert_eq!(outcomes.len(), 3);
    assert_eq!(outcomes[1].ending, "refused");
    assert!(!outcomes[1].passed && outcomes[2].passed);
}

#[test]
fn the_speed_up_is_the_sum_over_the_wall_time() {
    let list = steps(&["3", "3"]);
    let outcomes = schedule(&mut Fake::default(), &list, 2, |_, _| {});
    let text = report(&list, &outcomes, 4000, 2);
    assert!(text.contains("2 steps, 2 passed, 0 failed"), "{text}");
    assert!(text.contains("one by one   6.0 s"), "{text}");
    assert!(text.contains("speed-up     1.5x"), "{text}");
}
