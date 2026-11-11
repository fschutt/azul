//! W1 fact tests (ARCH29 C2a; `iso/facts/REALITY.tsv`). A fact is a claim about a system outside
//! the code (a kernel, a filesystem, a library) that a decision relies on. Reviewers stated six of
//! them "from memory", and a fake that was written from the same memory cannot contradict it: the
//! reader of `/sys/class/block/*/size` capped its read at the size `stat` reported, a directory of
//! regular files could not show that kernfs reports 4096 for a file that holds three bytes, and the
//! fix was pinned by that directory (NODE-INIT-1).
//!
//! A fact test asks the REAL system, once, with the standard library alone, and fails where the
//! system says no. It never skips: a fact that needs an OS runs on that OS and is listed as "not
//! asked here" on every other ([`check`] returns it), and its row in the ledger says on which OS
//! it is asked. The ledger and the tests cannot drift apart: the pair test reads the COMMITTED
//! ledger and checks that each fact is a row and that the row's `pinned_by` names the test that
//! asks it. A fake of an outside system is never the pin of a row.
//!
//! The facts of the ledger that need more than the standard library (a rusqlite, a kernel in a
//! namespace, a rented server) are the ledger's own `verify` column; this file is the part a
//! `cargo test` on the right OS can ask by itself.

use crate::pins::gate::kit::committed;

/// One fact: the ledger row, the OS it is asked on (`std::env::consts::OS`), and the question.
struct Fact {
    row: &'static str,
    os: &'static str,
    ask: fn() -> Result<(), String>,
}

/// The facts of this file, in the order of the ledger.
const FACTS: &[Fact] = &[
    Fact {
        row: "R01",
        os: "linux",
        ask: r01_a_sysfs_attribute_stats_as_a_page_and_holds_one_short_line,
    },
    Fact {
        row: "NI23-5",
        os: "linux",
        ask: ni23_5_a_procfs_setting_stats_as_empty_and_an_interface_flags_line_is_hex,
    },
];

/// Asks every fact of `os` and returns the rows it did not ask here (another OS has the system),
/// or one finding per fact that does not hold: its row, and what the real system said.
fn check(facts: &[Fact], os: &str) -> Result<Vec<&'static str>, String> {
    let mut not_here = Vec::new();
    let mut wrong = Vec::new();
    for fact in facts {
        if fact.os != os {
            not_here.push(fact.row);
        } else if let Err(why) = (fact.ask)() {
            wrong.push(format!("{}: {why}", fact.row));
        }
    }
    if wrong.is_empty() {
        Ok(not_here)
    } else {
        Err(wrong.join("\n"))
    }
}

/// R01 (NODE-INIT-1): an attribute of kernfs (`/sys/class/net/*/ifindex`, `/sys/class/block/*/size`)
/// stats as 4096 bytes, one page, whatever it holds, and reads to EOF as one short line. A reader
/// that sizes its read by `stat`, or caps it at the line it expects, is wrong on this system and
/// right on a directory of regular files, which is the only thing a fake can offer.
#[cfg(target_os = "linux")]
fn r01_a_sysfs_attribute_stats_as_a_page_and_holds_one_short_line() -> Result<(), String> {
    fn asked(path: &std::path::Path) -> Result<(), String> {
        let shown = path.display();
        let size = std::fs::metadata(path)
            .map_err(|e| format!("{shown}: {e}"))?
            .len();
        if size != 4096 {
            return Err(format!(
                "{shown} stats as {size} bytes, not the 4096 of a kernfs attribute"
            ));
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("{shown}: {e}"))?;
        if !text.ends_with('\n') || text.len() >= 64 || text.trim().is_empty() {
            return Err(format!(
                "{shown} reads as {text:?}: not one short line, which is what the reader's cap assumes"
            ));
        }
        Ok(())
    }
    // the loopback interface is in every network namespace
    asked(std::path::Path::new("/sys/class/net/lo/ifindex"))?;
    // a block device's size, where this sysfs has a block class (a minimal container may have none:
    // that is said by the directory's absence, and any other failure to read it is a failure)
    let blocks = std::path::Path::new("/sys/class/block");
    let entries = match std::fs::read_dir(blocks) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("{}: {e}", blocks.display())),
    };
    for entry in entries {
        let size = entry
            .map_err(|e| format!("{}: {e}", blocks.display()))?
            .path()
            .join("size");
        if size.is_file() {
            return asked(&size);
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn r01_a_sysfs_attribute_stats_as_a_page_and_holds_one_short_line() -> Result<(), String> {
    Err("R01 is asked on Linux".to_string())
}

/// NI23-5: a procfs setting stats as size 0 and still reads as its one line, and
/// `/sys/class/net/<if>/flags` is one line in hex with a `0x` (the loopback interface carries
/// IFF_LOOPBACK, bit 3 of the layout of `linux/if.h`, whose bit 0 is IFF_UP). Read only: the
/// ledger's `verify` also writes a sysctl, which needs root and is a boot test's.
#[cfg(target_os = "linux")]
fn ni23_5_a_procfs_setting_stats_as_empty_and_an_interface_flags_line_is_hex() -> Result<(), String>
{
    let proc = "/proc/sys/net/ipv4/ip_forward";
    let size = std::fs::metadata(proc)
        .map_err(|e| format!("{proc}: {e}"))?
        .len();
    if size != 0 {
        return Err(format!("{proc} stats as {size} bytes, not 0"));
    }
    let line = std::fs::read_to_string(proc).map_err(|e| format!("{proc}: {e}"))?;
    if line != "0\n" && line != "1\n" {
        return Err(format!("{proc} reads as {line:?}, not one line of 0 or 1"));
    }
    let flags = "/sys/class/net/lo/flags";
    let text = std::fs::read_to_string(flags).map_err(|e| format!("{flags}: {e}"))?;
    let value = text
        .strip_prefix("0x")
        .and_then(|rest| rest.strip_suffix('\n'))
        .ok_or_else(|| format!("{flags} reads as {text:?}, not one line `0x<hex>`"))
        .and_then(|hex| {
            u32::from_str_radix(hex, 16).map_err(|e| format!("{flags}: {hex:?} is no hex: {e}"))
        })?;
    if value & 0x8 == 0 {
        return Err(format!(
            "{flags} is {value:#x}: the loopback interface lacks IFF_LOOPBACK (0x8), so the layout of the flags is not linux/if.h's"
        ));
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn ni23_5_a_procfs_setting_stats_as_empty_and_an_interface_flags_line_is_hex() -> Result<(), String>
{
    Err("NI23-5 is asked on Linux".to_string())
}

/// Every fact whose system this OS has holds. The test the ledger's rows name.
#[test]
fn every_fact_of_this_os_holds() {
    match check(FACTS, std::env::consts::OS) {
        Ok(not_here) => {
            // not a skip: these rows name the OS that asks them
            for row in not_here {
                assert!(
                    FACTS
                        .iter()
                        .any(|f| f.row == row && f.os != std::env::consts::OS),
                    "{row}"
                );
            }
        }
        Err(wrong) => panic!("a fact about the real system does not hold:\n{wrong}"),
    }
}

/// The harness has a negative control: a fact that does not hold fails the run and names its row,
/// and a fact of another OS is not asked and is listed, never counted as holding.
#[test]
fn a_fact_that_does_not_hold_fails_with_its_row_and_one_of_another_os_is_listed_not_passed() {
    fn false_claim() -> Result<(), String> {
        Err("the real system said no".to_string())
    }
    fn true_claim() -> Result<(), String> {
        Ok(())
    }
    let facts = [
        Fact {
            row: "T-BAD",
            os: "testos",
            ask: false_claim,
        },
        Fact {
            row: "T-GOOD",
            os: "testos",
            ask: true_claim,
        },
        Fact {
            row: "T-OTHER",
            os: "otheros",
            ask: false_claim,
        },
    ];
    let wrong = check(&facts, "testos").unwrap_err();
    assert_eq!(wrong, "T-BAD: the real system said no");
    // on the other OS only its own fact is asked: this one fails, the rest are listed
    let wrong = check(&facts, "otheros").unwrap_err();
    assert_eq!(wrong, "T-OTHER: the real system said no");
    // on an OS none of them is for: nothing is asked and every row is listed
    assert_eq!(
        check(&facts, "noos").unwrap(),
        vec!["T-BAD", "T-GOOD", "T-OTHER"]
    );
}

/// The ledger and the tests cannot drift apart: every fact of [`FACTS`] is a row of the COMMITTED
/// `iso/facts/REALITY.tsv`, the row names the test that asks the facts in its `pinned_by` (the
/// path of the test function, taken from the function itself), and the row says on which OS.
#[test]
fn every_fact_names_its_row_and_the_row_names_it() {
    let ledger = committed::read("iso/facts/REALITY.tsv")
        .expect("the ledger is part of the checkout")
        .text;
    let mut lines = ledger.lines();
    let header: Vec<&str> = lines.next().expect("a header").split('\t').collect();
    let column = |name: &str| {
        header
            .iter()
            .position(|h| *h == name)
            .unwrap_or_else(|| panic!("the ledger has no column {name}: {header:?}"))
    };
    let (id, pinned, claim) = (column("id"), column("pinned_by"), column("claim"));
    let rows: Vec<Vec<&str>> = lines.map(|l| l.split('\t').collect()).collect();
    // the test function's own path, from the function item
    let named = std::any::type_name_of_val(&every_fact_of_this_os_holds);
    let named = named
        .split_once("facts_tests::")
        .map(|(_, rest)| format!("facts_tests::{rest}"))
        .unwrap_or_else(|| panic!("{named} is not in facts_tests"));
    for fact in FACTS {
        let row = rows
            .iter()
            .find(|r| r.get(id) == Some(&fact.row))
            .unwrap_or_else(|| panic!("{} is no row of iso/facts/REALITY.tsv", fact.row));
        let pinned_by = row.get(pinned).copied().unwrap_or_default();
        assert!(
            pinned_by.contains(&named),
            "{}: `pinned_by` is {pinned_by:?}, which does not name {named}",
            fact.row
        );
        assert!(
            row.get(claim).is_some_and(|c| !c.is_empty()),
            "{}: a row with no claim",
            fact.row
        );
    }
}
