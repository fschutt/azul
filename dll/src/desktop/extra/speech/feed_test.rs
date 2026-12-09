//! The feed: a bounded queue that never blocks the pusher, counts what it lost, takes what a
//! pusher gets wrong (nonsense samples, nonsense rates), and is let go when its last handle is.

use azul_css::{AzString, F32Vec};

use super::{FeedSet, SpeechFeed, FEED_QUEUE_MS, MAX_FEEDS, MAX_FEED_RATE, MAX_LABEL_CHARS, MIN_FEED_RATE};

fn feed(label: &str, rate: u32) -> SpeechFeed {
    SpeechFeed::create(AzString::from(label.to_string()), rate)
}

fn push(feed: &SpeechFeed, samples: Vec<f32>) {
    feed.push(F32Vec::from_vec(samples));
}

fn taken(feed: &SpeechFeed) -> (Vec<f32>, bool) {
    let mut out = Vec::new();
    let finished = feed.shared().expect("a feed").take(&mut out).finished;
    (out, finished)
}

#[test]
fn what_is_pushed_comes_out_in_order_and_once() {
    let feed = feed("Ana", 16_000);
    push(&feed, vec![0.1, 0.2, 0.3]);
    push(&feed, vec![0.4]);
    let (samples, finished) = taken(&feed);
    assert_eq!(samples, [0.1, 0.2, 0.3, 0.4]);
    assert!(!finished);
    assert!(taken(&feed).0.is_empty(), "taken sound is gone");
    assert_eq!(feed.dropped_samples(), 0);
    assert_eq!(feed.shared().unwrap().label(), "Ana");
    assert_eq!(feed.shared().unwrap().rate(), 16_000);
}

#[test]
fn a_stream_that_does_not_take_the_sound_loses_the_oldest_and_counts_it() {
    let feed = feed("Ana", 8_000);
    let capacity = (8_000 * FEED_QUEUE_MS / 1000) as usize;
    push(&feed, vec![0.5; capacity]);
    // Three more: the three oldest go.
    push(&feed, vec![0.25, 0.25, 0.25]);
    assert_eq!(feed.dropped_samples(), 3);
    let (samples, _) = taken(&feed);
    assert_eq!(samples.len(), capacity);
    assert_eq!(&samples[capacity - 3..], [0.25, 0.25, 0.25]);
    assert!(samples[..capacity - 3].iter().all(|s| *s == 0.5));
}

#[test]
fn one_push_longer_than_the_queue_keeps_its_newest_samples() {
    let feed = feed("Ana", 8_000);
    let capacity = (8_000 * FEED_QUEUE_MS / 1000) as usize;
    let mut samples = vec![0.1; 100];
    samples.extend(vec![0.9; capacity]);
    push(&feed, samples);
    assert_eq!(feed.dropped_samples(), 100);
    let (kept, _) = taken(&feed);
    assert_eq!(kept.len(), capacity);
    assert!(kept.iter().all(|s| *s == 0.9));
}

#[test]
fn a_closed_feed_is_finished_once_its_sound_is_taken_and_later_sound_is_dropped_and_counted() {
    let feed = feed("Ana", 16_000);
    push(&feed, vec![0.1, 0.2]);
    feed.close();
    assert!(feed.is_closed());
    push(&feed, vec![0.3, 0.4, 0.5]);
    assert_eq!(feed.dropped_samples(), 3);
    let (samples, finished) = taken(&feed);
    assert_eq!(samples, [0.1, 0.2], "what was pushed before the close is still there");
    assert!(finished);
}

#[test]
fn samples_that_are_not_numbers_are_silence_and_loud_ones_are_cut() {
    let feed = feed("Ana", 16_000);
    push(&feed, vec![f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 7.0, -7.0, 0.5]);
    assert_eq!(taken(&feed).0, [0.0, 0.0, 0.0, 1.0, -1.0, 0.5]);
}

#[test]
fn a_rate_and_a_label_beyond_what_makes_sense_are_kept_to_it_and_the_note_says_so() {
    let low = feed("Ana", 100);
    assert_eq!(low.shared().unwrap().rate(), MIN_FEED_RATE);
    assert!(low.note().as_str().contains("100 Hz"), "{}", low.note().as_str());
    let high = feed("Ana", 10_000_000);
    assert_eq!(high.shared().unwrap().rate(), MAX_FEED_RATE);
    let zero = feed("Ana", 0);
    assert_eq!(zero.shared().unwrap().rate(), MIN_FEED_RATE);
    let long = feed(&"x".repeat(MAX_LABEL_CHARS + 30), 16_000);
    assert_eq!(long.shared().unwrap().label().chars().count(), MAX_LABEL_CHARS);
    assert!(long.note().as_str().contains("label"), "{}", long.note().as_str());
    assert_eq!(feed("Ana", 48_000).note().as_str(), "", "a feed that is as it should be has nothing to say");
}

#[test]
fn a_default_handle_takes_nothing_and_says_it_is_closed() {
    let nothing = SpeechFeed::default();
    push(&nothing, vec![0.1; 10]);
    nothing.close();
    assert!(nothing.is_closed());
    assert_eq!(nothing.dropped_samples(), 0);
    assert_eq!(nothing.note().as_str(), "");
    assert!(nothing.arc().is_none());
}

#[test]
fn a_feed_is_in_one_stream_and_a_stream_takes_a_limited_number() {
    let set = FeedSet::new();
    let one = feed("Ana", 16_000);
    assert_eq!(set.add(&one.arc().unwrap()), Ok(()));
    assert_eq!(
        set.add(&one.arc().unwrap()),
        Err("the feed is in a stream already".to_string())
    );
    let other = FeedSet::new();
    assert!(other.add(&one.arc().unwrap()).is_err(), "not in a second stream either");
    // The feeds the thread has not seen yet are handed over once.
    assert_eq!(set.take_new().len(), 1);
    assert!(set.take_new().is_empty());
    // A place is free again when the stream lets the feed go.
    set.release(&one.arc().unwrap());
    assert_eq!(other.add(&one.arc().unwrap()), Ok(()));

    let full = FeedSet::new();
    let handles: Vec<SpeechFeed> = (0..MAX_FEEDS).map(|i| feed(&format!("f{i}"), 16_000)).collect();
    for handle in &handles {
        assert_eq!(full.add(&handle.arc().unwrap()), Ok(()));
    }
    let extra = feed("one too many", 16_000);
    let refused = full.add(&extra.arc().unwrap()).unwrap_err();
    assert!(refused.contains(&MAX_FEEDS.to_string()), "{refused}");
    // The refused feed was not left attached to the full stream: another stream takes it.
    assert_eq!(FeedSet::new().add(&extra.arc().unwrap()), Ok(()));
}

#[test]
fn a_closed_feed_is_not_taken_by_a_stream() {
    let closed = feed("Ana", 16_000);
    closed.close();
    assert_eq!(FeedSet::new().add(&closed.arc().unwrap()), Err("the feed is closed".to_string()));
}

#[test]
fn the_last_handle_going_closes_the_feed_for_the_stream_that_holds_it() {
    let set = FeedSet::new();
    let handle = feed("Ana", 16_000);
    assert_eq!(set.add(&handle.arc().unwrap()), Ok(()));
    // What the thread of the stream holds.
    let lane = set.take_new().pop().expect("the feed that was added");
    // The app's second handle goes: the first still pushes.
    let second = handle.clone();
    drop(second);
    assert!(!lane.is_closed());
    drop(handle);
    assert!(lane.is_closed(), "nobody is left to push: the speaker is gone");
}

#[test]
fn a_feed_the_stream_let_go_is_not_closed_by_its_handle_going() {
    let set = FeedSet::new();
    let handle = feed("Ana", 16_000);
    assert_eq!(set.add(&handle.arc().unwrap()), Ok(()));
    let lane = set.take_new().pop().expect("the feed that was added");
    set.release(&lane);
    drop(handle);
    assert!(!lane.is_closed(), "the stream does not hold it any more: nothing to finish");
}

#[test]
fn a_push_wakes_a_stream_that_waits_and_a_wait_without_sound_returns_at_its_time() {
    let set = FeedSet::new();
    let handle = feed("Ana", 16_000);
    assert_eq!(set.add(&handle.arc().unwrap()), Ok(()));
    // The add itself woke the stream once.
    set.wait(1_000);
    let began = std::time::Instant::now();
    let pusher = {
        let handle = handle.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            push(&handle, vec![0.1; 160]);
        })
    };
    set.wait(5_000);
    pusher.join().unwrap();
    assert!(began.elapsed() < std::time::Duration::from_millis(2_000), "the push woke the wait");
    let began = std::time::Instant::now();
    set.wait(60);
    assert!(began.elapsed() >= std::time::Duration::from_millis(50), "nothing came: the wait took its time");
}
