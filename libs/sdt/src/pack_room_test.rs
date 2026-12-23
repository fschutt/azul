use super::*;

fn limits() -> Limits {
    Limits { container_bytes: 1_000_000, entries: 3, unpacked_bytes: 2_000_000, path_bytes: 40, meta_bytes: 10_000, ..Limits::default() }
}

#[test]
fn a_picture_form_is_in_as_long_as_every_limit_has_room() {
    let mut room = Room::new(&limits(), 500);
    room.need("files/a.jpg", 600_000, 600_000);
    assert_eq!(room.offer("files/_azl/pic/avif/a.jpg", 300_000), Taken::NoRoom, "the package would be over 1,000,000 bytes with its headers and its signature");
    assert_eq!(room.offer("files/_azl/pic/webp/a.jpg", 200_000), Taken::In, "a smaller one after it still fits");
    assert_eq!(room.offer("files/_azl/pic/avif/b.jpg", 10), Taken::In);
    assert_eq!(room.offer("files/_azl/pic/avif/c.jpg", 10), Taken::NoRoom, "three files are the most");
    assert_eq!(room.offer("variants/br/index.html", 10), Taken::In, "a copy is no file of the site");
}

#[test]
fn a_long_path_and_a_full_list_of_digests_leave_a_form_out() {
    let mut room = Room::new(&Limits { entries: 1000, ..limits() }, 500);
    assert_eq!(room.offer(&format!("files/_azl/pic/avif/{}.jpg", "a".repeat(30)), 10), Taken::NoRoom);
    let fitting = (0..1000).take_while(|n| room.offer(&format!("files/_azl/pic/avif/{n}.jpg"), 10) == Taken::In).count();
    assert!((30..70).contains(&fitting), "{fitting} rows in 10,000 bytes");
}

#[test]
fn a_site_over_a_limit_leaves_no_room_and_nothing_wraps() {
    let mut room = Room::new(&limits(), 50_000);
    room.need("files/film.mp4", u64::MAX, u64::MAX / 2);
    assert_eq!(room.offer("variants/br/a.css", 1), Taken::NoRoom);
}
