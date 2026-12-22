//! Reading frames out of an MP4: seek to the keyframe, decode forward, and
//! go on from where the decoder already is when the frame lies ahead.

use super::*;

#[test]
fn a_seek_decodes_from_the_keyframe_unless_the_decoder_is_already_on_the_way() {
    // A fresh decoder starts at the keyframe.
    assert_eq!(feed_plan(None, 30, 37), 30..38);
    // Playing on: the decoder last took 37, so 38 needs 38 alone.
    assert_eq!(feed_plan(Some(38), 30, 38), 38..39);
    // A few frames ahead in the same group of pictures: no restart.
    assert_eq!(feed_plan(Some(38), 30, 41), 38..42);
    // Behind the decoder: back to the keyframe.
    assert_eq!(feed_plan(Some(38), 30, 33), 30..34);
    // In another group of pictures: from its keyframe.
    assert_eq!(feed_plan(Some(38), 60, 64), 60..65);
}

#[test]
fn a_media_time_maps_to_its_frame_and_back() {
    assert_eq!(media_ms(25, 25), 1000.0);
    assert_eq!(media_ms(0, 30), 0.0);
    let ms = media_ms(1, 30);
    assert!((ms - 33.333).abs() < 0.01, "{ms}");
}

#[test]
fn the_frame_cache_keeps_the_last_few_frames_and_finds_them_by_index() {
    let mut cache = FrameCache::with_capacity(3);
    for i in 0..5usize {
        cache.put(i, crate::render::Canvas::black(2, 2));
    }
    assert!(cache.get(0).is_none() && cache.get(1).is_none(), "the oldest went");
    assert!(cache.get(2).is_some() && cache.get(4).is_some());
    assert_eq!(cache.len(), 3);
}

#[test]
fn a_film_made_upright_on_a_phone_is_turned_clockwise() {
    let px = |v: u8| [v, v, v, 255];
    // 1 2 3
    // 4 5 6
    let lying = Canvas {
        width: 3,
        height: 2,
        rgba: [1, 2, 3, 4, 5, 6].into_iter().flat_map(px).collect(),
    };
    let reds = |c: &Canvas| c.rgba.chunks(4).map(|p| p[0]).collect::<Vec<u8>>();
    let up = turned(lying.clone(), 90);
    assert_eq!((up.width, up.height), (2, 3));
    assert_eq!(reds(&up), [4, 1, 5, 2, 6, 3]);
    assert_eq!(reds(&turned(lying.clone(), 180)), [6, 5, 4, 3, 2, 1]);
    assert_eq!(reds(&turned(up, 270)), reds(&lying));
    assert_eq!(turned(lying.clone(), 0), lying);
    assert_eq!(turned_size(1920, 1080, 90), (1080, 1920));
}

#[test]
fn a_film_keeps_its_shape_in_the_monitor_whichever_way_the_phone_was_held() {
    assert_eq!(decoder_size((1920, 1080), 0, 640, 360), (640, 360));
    assert_eq!(decoder_size((1920, 1080), 180, 640, 360), (640, 360));
    for degrees in [90, 270] {
        // upright it is as high as the monitor and narrow; the decoder works with the sensor's side up
        let (across, up) = decoder_size((1920, 1080), degrees, 640, 360);
        assert_eq!(across, 360, "{degrees}");
        assert!((202..=203).contains(&up), "{up}: 360 x 9 / 16, not the 640 of a lying film");
    }
}
