//! Who may ask what. The plan has a table with a right for each message, and the code has [`Ask::right`]; they say the same. And what the plan has
//! taken away is not in the code.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use azlin_contract::native::{Right, Verb};
use azlin_regbase::{DropId, RequestId};
use azlin_wire::{
    ids::ObjectName,
    question::{Ask, Question},
    scan,
    values::{Count, InboxCount, ReadBytes},
    verbs::*,
};

use crate::{
    bytes::{any_header, Dice},
    samples::{questions, rows, space},
};

static HEADING: &str = "### 2.5 table: the right of every message";

/// The rights that the node asks for beside the one of the message, with what it has looked up. The header alone does not say them.
static LOOKED_UP: [(Verb, Right); 3] = [
    (Verb::Watch, Right::Read),
    (Verb::PackCommit, Right::OwnUpload),
    (Verb::LinkRevoke, Right::Manage),
];

/// The name of a right as the table writes it: `Anybody`.
fn name(right: Right) -> String {
    format!("`{right:?}`")
}

/// For each message the right that stands first, and those in the sentence behind it.
fn table() -> BTreeMap<String, (Right, BTreeSet<Right>)> {
    let plan = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../planning/tables.md");
    let plan = fs::read_to_string(&plan).unwrap_or_else(|why| panic!("{}: {why}", plan.display()));
    let (_, behind) = plan.split_once(HEADING).expect("the heading of the table");
    let lines = behind
        .lines()
        .skip_while(|line| !line.starts_with("|---"))
        .skip(1)
        .take_while(|line| line.starts_with('|'));
    let mut table = BTreeMap::new();
    for line in lines {
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        let [verb, right, besides] = cells[..] else {
            panic!("not three cells: {line}")
        };
        let first = Right::ALL
            .iter()
            .copied()
            .find(|one| name(*one) == right)
            .unwrap_or_else(|| panic!("no right: {line}"));
        let others = Right::ALL
            .iter()
            .copied()
            .filter(|one| *one != first && besides.contains(&name(*one)))
            .collect();
        let verb = verb.trim_matches('`').to_string();
        assert!(
            table.insert(verb, (first, others)).is_none(),
            "stands twice: {line}"
        );
    }
    table
}

/// The rights that the code gives for a verb: the one of the first sample, and those of some hundred headers with every case in them.
fn in_the_code(verb: Verb) -> (Right, BTreeSet<Right>) {
    let first = questions()
        .into_iter()
        .find(|question| question.verb() == verb)
        .unwrap()
        .right();
    let line = format!("{} question", verb.name());
    let fields = rows()
        .into_iter()
        .find(|row| row.name == line)
        .unwrap()
        .fields;
    let mut dice = Dice(u64::from(verb.number()));
    let mut all = BTreeSet::new();
    for _ in 0..400 {
        let mut header = Vec::new();
        any_header(fields, &mut dice, &mut header);
        scan::check(&header, fields).unwrap();
        // Some have fields that contradict each other. Such a question is refused before anybody asks for its right.
        if let Ok(question) = Question::decode(verb, &header) {
            all.insert(question.right());
        }
    }
    (first, all)
}

/// Bob only reads in the space "office". Anna, who changes it, takes in what strangers send to its requests. Until then Bob gets none of it, whichever
/// message he tries.
#[test]
fn a_file_of_a_request_is_for_whoever_takes_it_in() {
    let (request, drop) = (RequestId::from_bytes([1; 16]), DropId::from_bytes([2; 16]));
    let (whole, start) = (HowMuch::ToTheEnd, ReadBytes::new(0).unwrap());
    let get = ObjectGet {
        space: space(),
        object: Wanted::Drop { request, drop },
        from: start,
        much: whole,
    };
    let locate = ObjectLocate {
        space: space(),
        object: ObjectName::Drop { request, drop },
        from: start,
        much: whole,
    };
    let list = ObjectList {
        space: space(),
        class: ObjectClass::Drop,
        which: WhichObjects::There,
        after: After::Start,
        most: Count::new(1).unwrap(),
    };
    let inbox = InboxList {
        of: InboxOf::Space { space: space() },
        after: AfterDrop::Start,
        most: InboxCount::new(1).unwrap(),
    };
    let rights = [get.right(), locate.right(), list.right(), inbox.right()];
    assert_eq!(rights, [Right::Change; 4]);
}

#[test]
fn every_message_has_the_right_of_the_table() {
    let mut table = table();
    let mut used = BTreeSet::new();
    let mut depends = Vec::new();
    for verb in Verb::ALL {
        let (first, mut others) = table
            .remove(verb.name())
            .unwrap_or_else(|| panic!("the table has no `{}`", verb.name()));
        for (looked_up, right) in LOOKED_UP {
            if looked_up == *verb {
                assert!(
                    others.remove(&right),
                    "`{}` does not say {right:?}",
                    verb.name()
                );
            }
        }
        let (sample, mut all) = in_the_code(*verb);
        assert!(
            sample == first || others.contains(&sample),
            "`{}`: {sample:?}",
            verb.name()
        );
        all.insert(sample);
        others.insert(first);
        assert_eq!(all, others, "`{}`", verb.name());
        if all.len() > 1 {
            depends.push(*verb);
        }
        used.extend(all);
    }
    assert!(
        table.is_empty(),
        "no verb has these names: {:?}",
        table.keys()
    );
    assert_eq!(
        depends,
        [
            Verb::RestoreGet,
            Verb::ObjectGet,
            Verb::ObjectLocate,
            Verb::ObjectList,
            Verb::LogAppend,
            Verb::LogGet,
            Verb::SpaceList,
            Verb::LinkUpdate,
            Verb::LinkList,
            Verb::InboxList,
            Verb::TeamLogAppend,
            Verb::TeamLogGet,
            Verb::MemberGet,
        ],
        "only here a field of the header decides"
    );
    assert_eq!(
        used,
        Right::ALL.iter().copied().collect(),
        "a right that no message needs"
    );
}

/// The messages, types and fields that the plan has taken away. Each was a second place for something that a signed entry says now, or a way in that
/// nobody needs.
#[test]
fn what_was_taken_away_is_not_in_the_code() {
    let gone = [
        "AccountLockdown",
        "AuditGet",
        "Condition",
        "Covers",
        "DeviceEnrollFinish",
        "EnrollmentProof",
        "FLAG_IDEMPOTENT",
        "Family",
        "FamilyId",
        "Hold",
        "LockChange",
        "READ_BEFORE_REPEAT",
        "RecoveryCode",
        "Removing",
        "Versions",
        "WipeRequested",
        "WithoutKey",
        "challenge",
        "wipe",
    ];
    let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut files = 0;
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            files += 1;
            // What a comment says about a word is no word of the protocol.
            let text = fs::read_to_string(&path).unwrap();
            let code = text
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"));
            for (number, line) in (1..).zip(code) {
                let words = line.split(|sign: char| !sign.is_alphanumeric() && sign != '_');
                for word in words {
                    assert!(
                        !gone.contains(&word),
                        "{}, line of code {number}: {word}",
                        path.display()
                    );
                }
            }
        }
    }
    assert!(files > 20, "only {files} files were read");
}
