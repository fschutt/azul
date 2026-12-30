//! What a person types on the recovery screen: the code from the paper, the text of a contact's card. Never a panic, and
//! what is accepted is the same code when it is printed again (planning/architecture.md section 1.4 rule 3).
#![no_main]

use libfuzzer_sys::fuzz_target;

#[path = "../../tests/common/strong_entry.rs"]
#[allow(dead_code)]
mod strong_entry;

fuzz_target!(|data: &[u8]| {
    strong_entry::way_text_entry(data);
});
