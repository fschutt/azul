use super::*;

fn tables(names: &[&str]) -> Tables {
    Tables::Known(names.iter().map(|name| (*name).to_string()).collect())
}

fn written(site: &str, names: &[&str]) -> Change {
    Change { site: site.to_string(), what: What::Tables(tables(names)) }
}

fn change(site: &str, what: What) -> Change {
    Change { site: site.to_string(), what }
}

fn answer(here: &Changes, seen: &Seen, site: &str, names: &[&str]) -> Holds {
    here.judge(seen, site, Of::Answer(&tables(names)))
}

#[test]
fn a_change_is_read_as_it_was_written() {
    let row = |value: &str| Change { site: "a.de".to_string(), what: What::Row { table: "wp options".to_string(), column: "option,name".to_string(), value: value.to_string() } };
    let page = |path: &str| Change { site: "a.de".to_string(), what: What::Page(path.to_string()) };
    let rows = [
        (written("a.de", &["wp_posts", "wp,x"]), "a.de t wp_posts,wp%2Cx"),
        (row("a\nb %"), "a.de r wp%20options option%2Cname a%0Ab%20%25"),
        (page("/m%C3%BC?p=1&q=2"), "a.de p /m%25C3%25BC?p=1&q=2"),
        (change("a.de", What::Tables(Tables::Unknown)), "a.de t *"),
        (written("a.de", &["*"]), "a.de t %2A"),
        (change("a.de", What::Shown), "a.de s"),
        (Change::all("a.de"), "a.de *"),
        (Change::all("*"), "* *"),
    ];
    for (change, line) in rows {
        assert_eq!(change.line(), line);
        assert_eq!(Change::read(line), change);
    }
    // Less exact, never less.
    assert_eq!(row(&"x".repeat(65)).line(), "a.de t wp%20options");
    assert_eq!(written("a.de", &["t"; 65]).line(), "a.de t *");
    assert_eq!(written("a.de", &["ä".repeat(1_000).as_str(); 60]).line(), "a.de *");
    assert_eq!(page(&"/".repeat(3_000)).line(), "a.de s");
    assert_eq!(Change::all(&"ä".repeat(9_000)).line(), "* *");
    for bad in ["", "a.de", "a.de x y", "a.de t ", "a.de t a,,b", "a.de r a b", "a.de p %4", "a.de p %ff", "a.de t a b", "a.de s x"] {
        assert_eq!(Change::read(bad), Change::all("*"), "{bad:?}");
    }
}

#[test]
fn an_answer_is_old_when_one_of_its_tables_changed_after_it_was_asked_for() {
    let (mut here, mut there) = (Changes::new("me", 1), Changes::new("s1", 7));
    let before = here.seen();
    let word = there.note(&[written("a.de", &["posts"])]).expect("a word");
    assert_eq!(here.hear(&word), Heard { changes: vec![written("a.de", &["posts"])], judge_all: false });
    assert_eq!(answer(&here, &before, "a.de", &["posts"]), Holds::No);
    assert_eq!(answer(&here, &before, "a.de", &["users"]), Holds::Yes);
    assert_eq!(answer(&here, &before, "b.de", &["posts"]), Holds::Yes);
    assert_eq!(here.judge(&before, "a.de", Of::Answer(&Tables::Unknown)), Holds::No);
    assert_eq!(answer(&here, &here.seen(), "a.de", &["posts"]), Holds::Yes);
    // The same for one that the other server asked for, and for one that this one asked for before the other had heard of it.
    assert_eq!(answer(&here, &there.seen(), "a.de", &["posts"]), Holds::Yes);
    here.note(&[written("a.de", &["users"])]);
    assert_eq!(answer(&here, &there.seen(), "a.de", &["users"]), Holds::No);
    // A write that nobody could read.
    let seen = here.seen();
    here.hear(&there.note(&[change("a.de", What::Tables(Tables::Unknown))]).expect("a word"));
    assert_eq!(answer(&here, &seen, "a.de", &["users"]), Holds::No);
}

#[test]
fn a_page_is_old_when_something_was_written_that_pages_show_and_not_with_every_table() {
    let (mut here, mut there) = (Changes::new("me", 1), Changes::new("s1", 7));
    let mut told = |what: What| {
        let seen = here.seen();
        here.hear(&there.note(&[change("a.de", what)]).expect("a word"));
        ["/p", "/q"].map(|page| here.judge(&seen, "a.de", Of::Page(page)))
    };
    assert_eq!(told(What::Tables(tables(&["views"]))), [Holds::Yes, Holds::Yes]);
    assert_eq!(told(What::Tables(Tables::Unknown)), [Holds::Yes, Holds::Yes]);
    assert_eq!(told(What::Page("/p".to_string())), [Holds::No, Holds::Yes]);
    assert_eq!(told(What::Shown), [Holds::No, Holds::No]);
    assert_eq!(told(What::All), [Holds::No, Holds::No]);
}

#[test]
fn an_announced_change_leaves_things_unsure_until_it_comes() {
    let (mut here, mut there) = (Changes::new("me", 1), Changes::new("s1", 7));
    here.hear(&there.note(&[written("a.de", &["x"])]).expect("a word"));
    let seen = here.seen();
    let _lost = there.note(&[written("a.de", &["posts"])]);
    let (boot, last) = there.numbers().says();
    assert!(!here.hear_of(&Arc::from("s1"), boot, last));
    assert_eq!(answer(&here, &seen, "a.de", &["posts"]), Holds::Unsure);
    let gap = here.numbers().gaps().remove(0);
    here.hear(&there.numbers().missed(&gap).expect("it is kept"));
    assert_eq!(answer(&here, &seen, "a.de", &["posts"]), Holds::No);
    assert_eq!(answer(&here, &seen, "a.de", &["users"]), Holds::Yes);
}

#[test]
fn a_server_that_starts_again_makes_old_what_was_made_before_and_nothing_after() {
    let (mut here, mut there) = (Changes::new("me", 1), Changes::new("s1", 7));
    for _ in 0..50 {
        here.hear(&there.note(&[written("a.de", &["posts"])]).expect("a word"));
    }
    let seen = here.seen();
    let mut there = Changes::new("s1", 8);
    let heard = here.hear(&there.note(&[written("b.de", &["posts"])]).expect("a word"));
    assert!(heard.judge_all);
    assert_eq!(answer(&here, &seen, "a.de", &["other"]), Holds::No);
    // Its numbers begin at one again: the fifty of before do not count against what is made now.
    assert_eq!(answer(&here, &here.seen(), "a.de", &["posts"]), Holds::Yes);
}

#[test]
fn more_names_than_are_noted_make_things_old_and_not_kept() {
    let mut here = Changes::new("me", 1);
    let seen = here.seen();
    for at in 0..=MOST_NAMES {
        here.note(&[written("a.de", &[&format!("t{at}")])]);
    }
    assert!(here.sites["a.de"].tables.len() <= MOST_NAMES);
    assert_eq!(answer(&here, &seen, "a.de", &["t0"]), Holds::No);
    let many: Vec<Change> = (0..3_000).map(|at| written("b.de", &[&format!("t{at}")])).collect();
    assert_eq!(here.note(&many).map(|word| word.lines), Some(vec!["b.de *".to_string()]));
}

/// Words that are lost, come twice and in any order, servers that start again: nothing that is old is ever said to hold once the server where
/// it changed was heard, and when everything has come, what nobody touched holds.
#[test]
fn whatever_the_network_does_no_old_thing_holds() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut random = |most: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % most
    };
    for _ in 0..60 {
        let mut here = Changes::new("me", 1);
        let mut there: Vec<Changes> = (0..4).map(|at| Changes::new(&format!("s{at}"), 100 + at)).collect();
        // What was made: what was known, the table, and whether it was touched since, by whom and with which number.
        let mut made: Vec<(Seen, String, Vec<Number>)> = Vec::new();
        let mut on_the_way: Vec<Word> = Vec::new();
        for step in 0..400 {
            let at = usize::try_from(random(4)).expect("small");
            match random(12) {
                0..=3 => {
                    let table = format!("t{}", random(6));
                    let word = there[at].note(&[written("a.de", &[&table])]).expect("a word");
                    let number = Number { origin: Arc::clone(&word.origin), boot: word.boot, number: word.last().expect("a number") };
                    made.iter_mut().filter(|(_, own, _)| *own == table).for_each(|(_, _, touched)| touched.push(number.clone()));
                    if random(4) > 0 {
                        on_the_way.push(word);
                    }
                }
                4..=7 if !on_the_way.is_empty() => {
                    let which = usize::try_from(random(on_the_way.len() as u64)).expect("small");
                    let word = if random(5) == 0 { on_the_way[which].clone() } else { on_the_way.swap_remove(which) };
                    here.hear(&word);
                }
                8 => {
                    let (boot, last) = there[at].numbers().says();
                    here.hear_of(&Arc::from(format!("s{at}")), boot, last);
                }
                9 => {
                    for gap in here.numbers().gaps() {
                        let own = there.iter().find(|one| **one.numbers().own() == *gap.origin).expect("a server");
                        match own.numbers().missed(&gap) {
                            Some(word) => drop(here.hear(&word)),
                            None => here.give_up(&gap),
                        }
                    }
                }
                10 if random(8) == 0 => there[at] = Changes::new(&format!("s{at}"), 1_000 + step),
                _ => made.push((here.seen(), format!("t{}", random(6)), Vec::new())),
            }
            for (seen, table, touched) in &made {
                if touched.iter().any(|number| here.knows(number)) {
                    assert_eq!(answer(&here, seen, "a.de", &[table]), Holds::No, "{seen:?} {table} {touched:?}");
                }
            }
        }
        on_the_way.clear();
        for one in &there {
            let (boot, last) = one.numbers().says();
            here.hear_of(one.numbers().own(), boot, last);
        }
        while let Some(gap) = here.numbers().gaps().first().cloned() {
            let own = there.iter().find(|one| **one.numbers().own() == *gap.origin).expect("a server");
            match own.numbers().missed(&gap) {
                Some(word) => drop(here.hear(&word)),
                None => here.give_up(&gap),
            }
        }
        for (seen, table, touched) in &made {
            let holds = answer(&here, seen, "a.de", &[table]);
            assert_ne!(holds, Holds::Unsure);
            assert!(touched.is_empty() || holds == Holds::No, "everything has come, and {seen:?} {table} still holds: {touched:?}");
        }
        assert_eq!(answer(&here, &here.seen(), "a.de", &["t1"]), Holds::Yes);
    }
}
