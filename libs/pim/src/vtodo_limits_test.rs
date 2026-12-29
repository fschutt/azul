//! A file of to-dos of a stranger: what is over a limit is left out and said, and the rest is read.

use super::*;

const LIST: &str = "9d4c1f3a-2b7e-4d10-8f6a-51c2e7b9a0d3";

const SMALL: TodoLimits = TodoLimits {
    todos: 3,
    tags: 4,
    title_chars: 20,
    problems: 2,
    said_chars: 10,
};

fn read_small(todos: &str) -> Imported {
    let now = NaiveDate::from_ymd_opt(2026, 10, 1).unwrap().and_time(NaiveTime::MIN);
    let mut n = 0;
    let mut ids = || {
        n += 1;
        format!("00000000-0000-4000-8000-{n:012}")
    };
    let text = format!("BEGIN:VCALENDAR\r\n{todos}END:VCALENDAR\r\n");
    read_within(&text, LIST, now, &mut ids, &|at| at, &SMALL)
}

fn todo(lines: &str) -> String {
    format!("BEGIN:VTODO\r\n{lines}END:VTODO\r\n")
}

#[test]
fn a_file_just_below_the_limits_is_read_whole() {
    let three = todo("SUMMARY:Water the ferns now\r\nCATEGORIES:a,b,c,d,A\r\n").repeat(3);
    let read = read_small(&three);
    assert_eq!(read.problems, Vec::<String>::new());
    assert_eq!(read.tasks.len(), 3);
    assert_eq!(read.tasks[0].tags, ["a", "b", "c", "d"]);
}

#[test]
fn what_is_over_a_limit_is_left_out_and_said() {
    let read = read_small(&todo("SUMMARY:Milk\r\n").repeat(5));
    assert_eq!((read.tasks.len(), read.problems.len()), (3, 1), "{:?}", read.problems);

    let read = read_small(&todo("SUMMARY:Milk\r\nCATEGORIES:a,b,c,d,e,f\r\n"));
    assert_eq!((read.tasks[0].tags.len(), read.problems.len()), (4, 1), "{:?}", read.problems);

    // cut between two letters, also where a letter has more than one byte
    let read = read_small(&todo(&format!("SUMMARY:{}\r\n", "\u{fc}".repeat(50))));
    assert_eq!(read.tasks[0].title, "\u{fc}".repeat(20));
    assert_eq!(read.problems.len(), 1, "{:?}", read.problems);

    // a mistake in every to-do does not fill the window
    let read = read_small(&todo("DESCRIPTION:no title\r\n").repeat(1_000));
    assert_eq!(read.problems.len(), 3, "{:?}", read.problems);
    assert!(read.problems[2].starts_with("998 more"), "{:?}", read.problems);
}
