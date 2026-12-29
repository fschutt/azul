use super::FileName;

fn received(name: &str) -> String {
    FileName::received(name, "file").into()
}

#[test]
fn a_received_name_is_the_last_part_of_a_path() {
    assert_eq!(received("report.pdf"), "report.pdf");
    assert_eq!(received("../../.ssh/authorized_keys"), "authorized_keys");
    assert_eq!(received("C:\\Users\\ada\\plan?.txt"), "plan_.txt");
    assert_eq!(received("../..\\x:y"), "x_y");
    assert_eq!(received("setup.exe/"), "setup.exe");
}

#[test]
fn a_name_hides_nothing() {
    assert_eq!(received("a\u{202E}fdp.exe"), "afdp.exe");
    assert_eq!(
        received("in\u{200B}voice.pdf\u{2066}.exe"),
        "invoice.pdf.exe"
    );
    assert_eq!(received(".bashrc"), "bashrc");
    assert_eq!(received("a.pdf .exe. "), "a.pdf .exe");
    assert_eq!(received("tab\there"), "tab_here");
}

#[test]
fn a_text_with_nothing_left_gets_the_fallback() {
    for name in ["", " / ", "...", " . . ", "\u{200B}"] {
        assert_eq!(
            FileName::received(name, "attachment").as_str(),
            "attachment",
            "{name:?}"
        );
    }
    assert_eq!(FileName::whole("", "").as_str(), "file");
}

#[test]
fn a_text_that_is_one_name_keeps_all_its_parts() {
    assert_eq!(
        FileName::whole("Invoice 12/2026.pdf", "file").as_str(),
        "Invoice 12_2026.pdf"
    );
    assert_eq!(
        FileName::whole("a/b\\c:d*e?f\"g<h>i|j", "file").as_str(),
        "a_b_c_d_e_f_g_h_i_j"
    );
}

#[test]
fn a_device_of_windows_is_no_name() {
    assert_eq!(received("CON.txt"), "_CON.txt");
    assert_eq!(received("com1"), "_com1");
}

#[test]
fn a_cut_name_keeps_its_ending() {
    let long = received(&format!("{}.pdf.exe", "a".repeat(300)));
    assert_eq!(long.chars().count(), FileName::LONGEST);
    assert!(long.ends_with("a.exe"), "{long}");
    let wide = received(&format!("{}.jpeg", "\u{e4}".repeat(400)));
    assert!(wide.ends_with(".jpeg") && wide.len() <= 240, "{wide}");
    assert_eq!(received(&"\u{e4}".repeat(150)), "\u{e4}".repeat(120));
    // an ending of 300 letters is none
    assert_eq!(
        received(&format!("a.{}", "b".repeat(300))).chars().count(),
        FileName::LONGEST
    );
}

#[test]
fn a_title_becomes_one_name_with_the_ending_of_the_format() {
    let name = |title: &str| FileName::of_title(title, "note", "pdf").to_string();
    assert_eq!(name("Q1/Q2: plan"), "Q1_Q2_ plan.pdf");
    assert_eq!(name("version 1.2"), "version 1.2.pdf");
    assert_eq!(name("  "), "note.pdf");
    assert_eq!(name("CON"), "_CON.pdf");
    let long = name(&"x".repeat(300));
    assert!(
        long.ends_with("x.pdf") && long.chars().count() == FileName::LONGEST,
        "{long}"
    );
}
