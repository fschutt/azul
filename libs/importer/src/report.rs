//! What an import did, line by line: the preview's numbers, and everything that was not taken over or not as it was.

use azul_appkit::phrase::{Phrase, Text};

use crate::{
    model::{Kind, Left},
    plan::Plan,
    run::Outcome,
};

/// The same reason for the same thing on one line with its count, the missing before the merely different, each group by its text.
#[must_use]
pub fn merged(left: &[Left]) -> Vec<Left> {
    let mut out: Vec<Left> = Vec::new();
    let mut at: std::collections::HashMap<(String, crate::model::Why), usize> = std::collections::HashMap::new();
    for line in left {
        match at.get(&(line.what.clone(), line.why.clone())) {
            Some(n) => out[*n].count += line.count,
            None => {
                at.insert((line.what.clone(), line.why.clone()), out.len());
                out.push(line.clone());
            }
        }
    }
    out.sort_by(|a, b| (!a.why.is_lost(), &a.why, &a.what).cmp(&(!b.why.is_lost(), &b.why, &b.what)));
    out
}

/// How many things are missing here, and how many are here with a difference.
#[must_use]
pub fn numbers(left: &[Left]) -> (usize, usize) {
    left.iter().fold((0, 0), |(lost, other), l| if l.why.is_lost() { (lost + l.count, other) } else { (lost, other + l.count) })
}

/// One line: `Shopping list: the export has only its name`, with the count when it stands for more.
#[must_use]
pub fn line(left: &Left) -> Text {
    let head = if left.count > 1 { format!("{} ({}): ", left.what, left.count) } else { format!("{}: ", left.what) };
    Text::plain(head).then(left.why.phrase())
}

/// The whole report as lines. `say` puts a text into the window's language.
#[must_use]
pub fn text(plan: &Plan, outcome: Option<&Outcome>, say: &dyn Fn(&Text) -> String) -> String {
    let mut out = String::new();
    let mut push = |line: &str| {
        out.push_str(line);
        out.push('\n');
    };
    let mut left = plan.left.clone();
    if let Some(outcome) = outcome {
        push(&say(&Phrase::new("azimport-report-title").arg("when", azul_storage::time::iso8601(outcome.run.started).as_str()).into()));
        push(&outcome.run.services.join(", "));
        push("");
        push(&say(&Text::key("azimport-report-taken")));
        for (kind, count) in &outcome.written {
            push(&format!("  {}", say(&counted(*kind, *count))));
        }
        left.extend(outcome.left.iter().cloned());
    }
    // what was there already is named one by one: the person decided on it by its number alone
    let (copied, there): (Vec<&crate::plan::Item>, Vec<_>) = plan
        .items
        .iter()
        .filter(|i| i.state != crate::plan::State::New)
        .partition(|i| outcome.is_some_and(|o| o.copies) && i.state != crate::plan::State::Same);
    for (key, items) in [("azimport-report-copies", copied), ("azimport-report-there", there)] {
        if items.is_empty() {
            continue;
        }
        push("");
        push(&say(&Text::key(key)));
        for item in items {
            let key = match item.state {
                crate::plan::State::Changed => "azimport-state-changed",
                crate::plan::State::Likely => "azimport-state-likely",
                _ => "azimport-state-same",
            };
            push(&format!("  {}: {}", item.title, say(&Text::key(key))));
        }
    }
    for (key, lost) in [("azimport-report-left", true), ("azimport-report-different", false)] {
        let lines: Vec<Left> = merged(&left).into_iter().filter(|l| l.why.is_lost() == lost).collect();
        if !lines.is_empty() {
            push("");
            push(&say(&Text::key(key)));
            for left in &lines {
                push(&format!("  {}", say(&line(left))));
            }
        }
    }
    if !plan.others.is_empty() {
        push("");
        push(&say(&Text::key("azimport-report-others")));
        for (kind, count) in &plan.others {
            push(&format!("  {}: {}", kind.app(), say(&counted(*kind, *count))));
        }
    }
    out
}

/// `312 notes`.
#[must_use]
pub fn counted(kind: Kind, count: usize) -> Text {
    Phrase::new(kind.message_id()).arg("count", count).into()
}

#[cfg(test)]
#[path = "report_test.rs"]
mod report_test;
