use std::cell::Cell;

use super::*;

const GIB: u64 = 1 << 30;

fn disk(free: u64) -> Disk {
    Disk { total: 100 * GIB, free }
}

#[test]
fn a_job_starts_while_the_disk_has_room_and_nothing_is_cleaned() {
    let mut cleaned = 0;
    assert_eq!(admit_with(&Settings::default(), &|| Some(disk(5 * GIB)), &mut |bytes| cleaned += bytes), Ok(()));
    assert_eq!(cleaned, 0);
}

#[test]
fn a_low_disk_is_cleaned_by_what_it_lacks_and_the_job_starts() {
    let free = Cell::new(3 * GIB);
    let mut asked = 0;
    let answer = admit_with(&Settings::default(), &|| Some(disk(free.get())), &mut |bytes| {
        asked = bytes;
        free.set(free.get() + bytes);
    });
    assert_eq!((answer, asked), (Ok(()), GIB));
}

#[test]
fn a_disk_that_stays_low_refuses_the_job_with_the_numbers() {
    let why = admit_with(&Settings::default(), &|| Some(disk(3 * GIB)), &mut |_| {}).unwrap_err();
    assert!(why.contains("free") && why.contains("keep_free_mb"), "{why}");
}

#[test]
fn the_setting_counts_up_to_a_tenth_of_the_disk() {
    let mut settings = Settings { disk_keep_free_mb: Some(1024), ..Settings::default() };
    assert_eq!(keep_free(&settings, disk(0)), GIB);
    settings.disk_keep_free_mb = Some(1 << 20);
    assert_eq!(keep_free(&settings, disk(0)), 10 * GIB);
}

#[test]
fn a_running_job_is_stopped_only_when_the_disk_is_nearly_full() {
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(Watch::with(here, 0).full().is_none());
    let mut watch = Watch::with(here, u64::MAX);
    assert!(watch.full().is_some_and(|why| why.contains("the disk is full")));
    assert!(watch.full().is_none(), "the next look comes two seconds later");
}
