//! The page, drawn on a small terminal: [`Terminal`] does what the kernel's text screen does with the
//! commands that [`Painter`] sends, so the tests read what a person would see.

use super::*;

/// A terminal of `rows` by `cols` letters that knows the commands the page and init's lines use. Any
/// other command is a mistake of the page, and the test fails.
struct Terminal {
    cells: Vec<Vec<char>>,
    /// The cursor: row and column, from 0.
    at: (usize, usize),
    kept: (usize, usize),
    /// The rows that scroll: the first, and the one behind the last.
    scroll: (usize, usize),
    /// How many commands moved the cursor to a row.
    rows_drawn: usize,
}

impl Terminal {
    fn new(size: Size) -> Terminal {
        let (rows, cols) = (usize::from(size.rows), usize::from(size.cols));
        Terminal {
            cells: vec![vec![' '; cols]; rows],
            at: (0, 0),
            kept: (0, 0),
            scroll: (0, rows),
            rows_drawn: 0,
        }
    }

    fn line_feed(&mut self) {
        if self.at.0 + 1 == self.scroll.1 {
            let cols = self.cells[0].len();
            self.cells.remove(self.scroll.0);
            self.cells.insert(self.scroll.1 - 1, vec![' '; cols]);
        } else if self.at.0 + 1 < self.cells.len() {
            self.at.0 += 1;
        }
    }

    fn write(&mut self, text: &str) {
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            match c {
                '\r' => self.at.1 = 0,
                '\n' => self.line_feed(),
                '\x1b' => match chars.next() {
                    Some('7') => self.kept = self.at,
                    Some('8') => self.at = self.kept,
                    Some('[') => {
                        let mut numbers = String::new();
                        let end = loop {
                            match chars.next() {
                                Some(c) if c.is_ascii_alphabetic() => break c,
                                Some(c) => numbers.push(c),
                                None => panic!("a command without its end: {text:?}"),
                            }
                        };
                        self.command(&numbers, end);
                    }
                    other => panic!("an unknown command: ESC {other:?}"),
                },
                c if c.is_control() => panic!("a control character: {c:?}"),
                c => {
                    if self.at.1 == self.cells[0].len() {
                        self.at.1 = 0;
                        self.line_feed();
                    }
                    self.cells[self.at.0][self.at.1] = c;
                    self.at.1 += 1;
                }
            }
        }
    }

    fn command(&mut self, numbers: &str, end: char) {
        let n: Vec<usize> = numbers.split(';').filter_map(|n| n.parse().ok()).collect();
        match (end, n.as_slice()) {
            ('H', [row, col]) => {
                self.at = (row - 1, col - 1);
                self.rows_drawn += 1;
            }
            ('K', [2]) => self.cells[self.at.0].fill(' '),
            ('r', [first, last]) => {
                self.scroll = (first - 1, *last);
                self.at = (0, 0);
            }
            ('m', [0 | 1 | 7]) => {}
            ('l', []) if numbers == "?25" => {}
            _ => panic!("an unknown command: ESC [ {numbers} {end}"),
        }
    }

    fn rows(&self) -> Vec<String> {
        self.cells
            .iter()
            .map(|r| r.iter().collect::<String>().trim_end().to_string())
            .collect()
    }

    fn text(&self) -> String {
        self.rows().join("\n")
    }
}

/// A server that has just been given its image: it has no settings and no address.
fn new_server() -> Facts {
    Facts {
        version: "0.3.2".into(),
        processor: "x86-64",
        node: None,
        addresses: Vec::new(),
        step: Step::WaitingForSettings,
        step_for: Duration::from_secs(95),
        waits_for: None,
        fault: None,
        warning: None,
    }
}

const EVERY_STEP: [Step; 13] = [
    Step::Starting,
    Step::WaitingForSettings,
    Step::SettingsUnreadable,
    Step::Network,
    Step::DisksAndClock,
    Step::StorageStarting,
    Step::Running,
    Step::NotAnswering,
    Step::FromIso(FromIso::WaitsForAzCtl),
    Step::FromIso(FromIso::NoSettings),
    Step::FromIso(FromIso::DiskNotStarted),
    Step::FromIso(FromIso::TakesNoOrders),
    Step::Stopping,
];

/// The rows of the page as one text, with the breaks of the rows taken out.
fn said(facts: &Facts) -> String {
    let rows: Vec<String> = facts.rows(80).into_iter().map(|r| r.text).collect();
    rows.join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A server without settings and without a network says exactly that, for how long, and what the person
/// in front of it can do.
#[test]
fn a_new_server_says_that_it_has_no_settings_and_no_address() {
    let page = said(&new_server());
    for part in [
        "Azlin Storage 0.3.2 (x86-64)",
        "Name: not set up yet",
        "Address: no address yet, trying",
        "Now: waiting for its settings, for 1 min 35 s",
        "Set this server up in AzCtl on your computer.",
        "Check the network cable",
    ] {
        assert!(page.contains(part), "{part:?} is missing: {page}");
    }
    // with an address, the cable is no question any more
    let mut with = new_server();
    with.addresses = vec![
        "203.0.113.10".parse().unwrap(),
        "2001:db8::10".parse().unwrap(),
    ];
    let page = said(&with);
    assert!(
        page.contains("Address: 203.0.113.10, 2001:db8::10"),
        "{page}"
    );
    assert!(!page.contains("cable"), "{page}");
}

/// Every step has a sentence for what happens and one for what to do, and the page has the same number
/// of rows in each: a page that grew would lie over init's lines.
#[test]
fn every_step_says_what_happens_and_what_to_do() {
    for step in EVERY_STEP {
        for addresses in [vec![], vec!["203.0.113.10".parse().unwrap()]] {
            for width in [20, 80, 240] {
                let facts = Facts {
                    step,
                    addresses: addresses.clone(),
                    waits_for: Some("the clock".into()),
                    fault: Some("the kernel crashed ".repeat(20)),
                    warning: Some(Warning {
                        text: "x".repeat(700),
                        ago: Duration::from_secs(5),
                    }),
                    ..new_server()
                };
                let rows = facts.rows(width);
                assert_eq!(rows.len(), HEIGHT, "{step:?} at {width}");
                assert!(rows.iter().all(|r| r.text.len() <= width), "{rows:?}");
                assert_eq!(rows.last().unwrap().text, "-".repeat(width));
            }
        }
        let page = said(&Facts {
            step,
            ..new_server()
        });
        let now = page.split("Now: ").nth(1).expect("a step");
        assert!(now.contains(", for 1 min 35 s"), "{page}");
        let to_do = page.split("To do: ").nth(1).expect("what to do");
        assert!(to_do.trim_end_matches('-').len() > 12, "{page}");
    }
}

/// What the storage service's start waits for is on the page while it waits, and not afterwards.
#[test]
fn the_page_says_what_the_storage_service_waits_for() {
    let mut facts = Facts {
        node: Some(3),
        step: Step::DisksAndClock,
        waits_for: Some("the first look at the disks".into()),
        ..new_server()
    };
    let page = said(&facts);
    assert!(page.contains("Name: n3"), "{page}");
    assert!(
        page.contains("Needs: the first look at the disks"),
        "{page}"
    );
    facts.step = Step::Running;
    let page = said(&facts);
    assert!(page.contains("the storage service is running"), "{page}");
    assert!(!page.contains("first look"), "{page}");
}

/// A crash and a warning are both on the page, the crash first, also with the longest texts around them:
/// the sentence that explains a dark server must not be the one that is cut off.
#[test]
fn a_fault_and_a_warning_stay_on_the_page() {
    let facts = Facts {
        fault: Some("the kernel crashed before this start: Kernel panic - not syncing".into()),
        warning: Some(Warning {
            text: "dhcp: eth0: no answer".into(),
            ago: Duration::from_secs(7),
        }),
        addresses: Vec::new(),
        ..new_server()
    };
    let page = said(&facts);
    let fault = page
        .find("Fault: the kernel crashed before this start")
        .expect("the fault");
    let warning = page
        .find("Warning: (7 s ago) dhcp: eth0: no answer")
        .expect("the warning");
    assert!(fault < warning, "{page}");
}

/// The lines of init scroll below the page and never through it, a new page is drawn over the old one,
/// and the line after it goes on where the last one ended.
#[test]
fn lines_scroll_below_the_page_and_the_page_stays() {
    for size in [
        Size::PC,
        Size {
            rows: 48,
            cols: 160,
        },
    ] {
        let mut screen = Terminal::new(size);
        let mut painter = Painter::default();
        let mut facts = new_server();
        screen.write("kernel text from before the page\r\n");
        screen.write(&painter.paint(&facts, size));
        for i in 0..200u64 {
            screen.write(&format!(
                "azlin-init: line {i} {}\r\n",
                "y".repeat((i % 97) as usize)
            ));
            facts.step_for = Duration::from_secs(100 + i);
            screen.write(&painter.paint(&facts, size));
        }
        let rows = screen.rows();
        assert!(
            rows[0].starts_with(" Azlin Storage 0.3.2"),
            "{}",
            screen.text()
        );
        assert!(screen
            .text()
            .contains("waiting for its settings, for 4 min 59 s"));
        assert_eq!(rows[HEIGHT - 1], "-".repeat(usize::from(size.cols)));
        let below = rows[HEIGHT..].join("\n");
        assert!(
            below.contains("line 199") && below.contains("line 198"),
            "{below}"
        );
        let above = rows[..HEIGHT].join("\n");
        assert!(!above.contains("line "), "{above}");
        assert!(!above.contains("kernel text"), "{above}");
    }
}

/// A page that differs in its seconds sends one row, the same page sends no byte, and a screen that
/// changed its size (the graphics driver came up) or lost its content gets the whole page again.
#[test]
fn only_what_changed_is_drawn() {
    let mut painter = Painter::default();
    let mut screen = Terminal::new(Size::PC);
    let mut facts = new_server();
    screen.write(&painter.paint(&facts, Size::PC));
    // the cursor's first place, and every row
    assert_eq!(screen.rows_drawn, HEIGHT + 1);
    assert_eq!(painter.paint(&facts, Size::PC), "");
    facts.step_for += Duration::from_secs(1);
    screen.write(&painter.paint(&facts, Size::PC));
    assert_eq!(screen.rows_drawn, HEIGHT + 2);
    let big = Size {
        rows: 48,
        cols: 160,
    };
    let mut other = Terminal::new(big);
    other.write(&painter.paint(&facts, big));
    assert_eq!(other.rows_drawn, HEIGHT + 1);
    painter.forget();
    let mut again = Terminal::new(big);
    again.write(&painter.paint(&facts, big));
    assert_eq!(again.text(), other.text());
}

/// A screen with few rows keeps room for init's lines: the page is cut, and a screen of five rows gets
/// none.
#[test]
fn a_small_screen_keeps_room_for_the_lines() {
    let size = Size { rows: 12, cols: 40 };
    let mut screen = Terminal::new(size);
    screen.write(&Painter::default().paint(&new_server(), size));
    screen.write("a line\r\n");
    let rows = screen.rows();
    assert!(rows[0].contains("Azlin Storage"), "{}", screen.text());
    assert_eq!(rows[10], "a line", "{}", screen.text());
    assert_eq!(
        Painter::default().paint(&new_server(), Size { rows: 5, cols: 80 }),
        ""
    );
    assert_eq!(
        Painter::default().paint(&new_server(), Size { rows: 0, cols: 0 }),
        ""
    );
}

/// Free text on the page cannot move the cursor, clear the screen or break the rows: its control
/// characters are blanks, and a letter that a PC's text screen may not have is a question mark.
#[test]
fn free_text_cannot_command_the_terminal() {
    let facts = Facts {
        warning: Some(Warning {
            text: "a\x1b[2Jb\r\nc\u{9b}1m\u{fc}".into(),
            ago: Duration::from_secs(1),
        }),
        ..new_server()
    };
    let page = said(&facts);
    assert!(page.contains("(1 s ago) a [2Jb c 1m?"), "{page}");
    assert!(facts
        .rows(80)
        .iter()
        .all(|r| r.text.bytes().all(|b| (b' '..=b'~').contains(&b))));
}

#[test]
fn durations_are_words_for_a_person() {
    for (s, words) in [
        (0, "0 s"),
        (59, "59 s"),
        (200, "3 min 20 s"),
        (7500, "2 h 5 min"),
        (90_000, "1 day 1 h"),
        (266_400, "3 days 2 h"),
    ] {
        assert_eq!(duration(Duration::from_secs(s)), words);
    }
}
