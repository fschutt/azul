use super::{lowered, Register, Row};
use crate::gate::Hit;

const TEXT: &str = "# the places that are left\n2 a.rs\n1 b.rs | the one reader\n";

fn hit(rel: &str, line: usize) -> Hit {
    Hit { rel: rel.into(), line, rule: "read".into(), text: "env::var(\"X\")".into() }
}

fn as_written() -> Vec<Hit> {
    vec![hit("a.rs", 1), hit("a.rs", 2), hit("b.rs", 3)]
}

#[test]
fn a_register_that_says_what_the_code_holds_has_no_finding() {
    let register = Register::parse(TEXT).unwrap();
    assert_eq!(register.rows()[1], Row { file: "b.rs".into(), count: 1, stays: Some("the one reader".into()) });
    let judged = register.judge(&as_written());
    assert!(judged.more.is_empty() && judged.fewer.is_empty(), "{judged:?}");
}

#[test]
fn one_place_more_is_named_with_its_line_also_in_a_file_without_a_row() {
    let register = Register::parse(TEXT).unwrap();
    let judged = register.judge(&[as_written(), vec![hit("c.rs", 9)]].concat());
    assert_eq!(judged.more, ["c.rs: 1 places, and the register allows 0:\n    line 9: env::var(\"X\")"]);
    assert_eq!(register.judge(&[as_written(), vec![hit("b.rs", 7)]].concat()).more.len(), 1);
}

#[test]
fn one_place_less_is_a_finding_until_it_is_written_down() {
    let left = &as_written()[1..];
    assert_eq!(Register::parse(TEXT).unwrap().judge(left).fewer, ["a.rs: the register says 2, and 1 are left"]);
    let text = lowered(TEXT, left).unwrap();
    assert_eq!(text, "# the places that are left\n1 a.rs\n1 b.rs | the one reader\n");
    assert!(Register::parse(&text).unwrap().judge(left).fewer.is_empty());
    assert_eq!(lowered(TEXT, &[]).unwrap(), "# the places that are left\n", "a file without a place loses its row");
}

#[test]
fn writing_the_numbers_down_never_raises_one() {
    let more = [as_written(), vec![hit("a.rs", 5), hit("c.rs", 1)]].concat();
    assert_eq!(lowered(TEXT, &more).unwrap(), TEXT);
}

#[test]
fn a_file_with_many_places_shows_each_line_once_and_twenty_lines_at_most() {
    let hits: Vec<Hit> = (1..=25).flat_map(|line| [hit("c.rs", line), hit("c.rs", line)]).collect();
    let judged = Register::parse("").unwrap().judge(&hits);
    let lines: Vec<&str> = judged.more[0].lines().collect();
    assert_eq!(lines[0], "c.rs: 50 places, and the register allows 0:");
    assert_eq!((lines.len(), lines[1], lines[20]), (22, "    line 1: env::var(\"X\")", "    line 20: env::var(\"X\")"));
    assert_eq!(lines[21], "    and 5 more lines");
}

#[test]
fn a_line_that_cannot_be_read_is_an_error() {
    for wrong in ["a.rs", "0 a.rs", "x a.rs", "1 a.rs |", "1 b.rs\n1 a.rs", "1 a.rs\n1 a.rs"] {
        assert!(Register::parse(wrong).is_err(), "{wrong}");
        assert!(lowered(wrong, &[]).is_err(), "{wrong}");
    }
}
