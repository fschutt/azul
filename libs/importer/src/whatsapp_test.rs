use super::*;
use crate::{model::Kind, testing::Bed};

fn at(text: &str, order: Order) -> String {
    stamp(text).and_then(|s| s.at(order)).map(|t| t.to_string()).unwrap_or_else(|| "none".into())
}

#[test]
fn dates_of_iphone_and_android_in_several_languages() {
    assert_eq!(at("31.12.23, 23:59:59", Order::DayFirst), "2023-12-31 23:59:59");
    assert_eq!(at("12/31/23, 11:59 PM", Order::MonthFirst), "2023-12-31 23:59:00");
    assert_eq!(at("12/31/23, 12:05\u{202f}AM", Order::MonthFirst), "2023-12-31 00:05:00");
    assert_eq!(at("31/12/2023 23:59", Order::DayFirst), "2023-12-31 23:59:00");
    assert_eq!(at("5/1/24, 9:03 p.\u{a0}m.", Order::DayFirst), "2024-01-05 21:03:00");
    assert_eq!(at("2023-12-31, 23:59", Order::DayFirst), "2023-12-31 23:59:00");
    for bad in ["hello", "31.12.23", "99:99", "31.12.23, 25:00", "1.2, 3:4", "31.12.23, 13:00 PM"] {
        assert_eq!(at(bad, Order::DayFirst), "none", "{bad}");
    }
}

fn order(lines: &[&str]) -> (Order, bool) {
    order_of(&lines.iter().map(|l| stamp(l).unwrap()).collect::<Vec<_>>())
}

#[test]
fn the_order_of_day_and_month_is_found_or_said_to_be_unknown() {
    assert_eq!(order(&["1/2/24, 1:00", "13/2/24, 1:00"]), (Order::DayFirst, true));
    assert_eq!(order(&["1/2/24, 1:00", "1/13/24, 1:00"]), (Order::MonthFirst, true));
    // no number over 12: time goes forward
    assert_eq!(order(&["3/1/24, 1:00", "3/2/24, 1:00", "4/1/24, 1:00"]), (Order::MonthFirst, true));
    assert_eq!(order(&["1/3/24, 1:00", "2/3/24, 1:00", "1/4/24, 1:00"]), (Order::DayFirst, true));
    assert_eq!(order(&["1/2/24, 1:00"]), (Order::DayFirst, false));
    assert_eq!(order(&["1/2/24, 1:00 PM"]), (Order::MonthFirst, false));
    assert_eq!(order(&["1.2.24, 1:00"]), (Order::DayFirst, true));
}

#[test]
fn an_iphone_chat_becomes_pages_and_its_media_stay_files() {
    let bed = Bed::new("wa-ios");
    let chat = "\u{200e}[30.11.23, 22:00:00] Anna Berg: \u{200e}Messages are end-to-end encrypted.\n[30.11.23, 22:01:00] Anna Berg: Hi *you*\nsecond line\n[01.12.23, 08:00:00] Ben: \u{200e}<Anhang: 00000003-PHOTO.jpg>\n";
    let zip = bed.zip("WhatsApp Chat - Anna Berg.zip", &[("_chat.txt", chat.as_bytes()), ("00000003-PHOTO.jpg", b"JPG"), ("extra.opus", b"SND")]);
    let (_, found) = bed.read(&[zip], &[Kind::Notes, Kind::Files]);
    let pages: Vec<(&str, &str)> = found.notes.iter().map(|n| (n.title.as_str(), n.markdown.as_str())).collect();
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[0].0, "Anna Berg 2023-11");
    assert!(pages[0].1.starts_with("## 2023-11-30\n\n**Anna Berg** 22:00: "), "{}", pages[0].1);
    assert!(pages[0].1.ends_with("**Anna Berg** 22:01: Hi \\*you\\*\n\nsecond line"), "{}", pages[0].1);
    assert!(pages[1].1.contains("00000003-PHOTO.jpg"), "{}", pages[1].1);
    assert_eq!(found.notes[0].notebook, "Anna Berg");
    let files: Vec<&str> = found.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(files, vec!["Anna Berg.txt", "00000003-PHOTO.jpg", "extra.opus"]);
    assert!(found.left.is_empty(), "{:?}", found.left);
}

#[test]
fn an_android_chat_with_a_notice_and_an_unclear_date_order() {
    let bed = Bed::new("wa-android");
    let path = bed.path("WhatsApp Chat with Lake trip.txt");
    std::fs::write(&path, "1/2/24, 21:00 - Anna created group \"Lake trip\"\n1/2/24, 21:01 - Anna: who comes?\n").unwrap();
    let (_, found) = bed.read(&[path], &[Kind::Notes]);
    assert_eq!(found.notes[0].markdown, "## 2024-02-01\n\n21:00 Anna created group \"Lake trip\"\n\n**Anna** 21:01: who comes?");
    assert_eq!(found.left.iter().map(|l| &l.why).collect::<Vec<_>>(), vec![&Why::DateOrder]);
}

#[test]
fn a_name_is_a_chats_only_with_whatsapps_words() {
    assert_eq!(chat_name("WhatsApp Chat mit Oma.txt").as_deref(), Some("Oma"));
    assert_eq!(chat_name("WhatsApp Chat - Oma.zip").as_deref(), Some("Oma"));
    assert_eq!(chat_name("Oma.txt"), None);
    assert_eq!(chat_name("WhatsApp Chat with .txt"), None);
}
